# Native Windows SCM smoke test. Run after compiling the app and preparing its
# bundled runtime. Hosted Windows CI is already elevated; no user password is
# collected, persisted or passed by this test.
param(
    [Parameter(Mandatory=$true)][string]$Executable,
    [Parameter(Mandatory=$true)][string]$Resources
)
$ErrorActionPreference = 'Stop'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'This native service integration test requires an elevated Windows CI account' }
$ownerSid = $identity.User.Value
$root = Join-Path ([IO.Path]::GetTempPath()) ('llama-deck-service-smoke-' + [Guid]::NewGuid().ToString('N'))
$data = Join-Path $root 'User data with spaces'
$models = Join-Path $root 'Models with spaces'
New-Item -ItemType Directory -Path $data,$models -Force | Out-Null
# Elevated CI otherwise defaults ownership to BUILTIN\Administrators. Actual
# desktop installs create these folders as the normal controlling user.
foreach ($path in @($root,$data,$models)) {
    $acl = Get-Acl -LiteralPath $path
    $acl.SetOwner($identity.User)
    Set-Acl -LiteralPath $path -AclObject $acl
}
$sourceSentinel = Join-Path $models 'preserve-model.txt'
[IO.File]::WriteAllText($sourceSentinel, 'keep this local model data')
$settings = @{ downloadDirectory=$models; modelDirectories=@($models); runnerBeforeLogin=$false; runnerAutostart=$false; appAutostart=$false; apiPort=19283 }
[IO.File]::WriteAllText((Join-Path $data 'settings.json'), ($settings | ConvertTo-Json -Depth 8))
$sha = [Security.Cryptography.SHA256]::Create()
$key = $ownerSid + [char]0 + $data.ToLowerInvariant()
$digest = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($key))
$name = 'LlamaDeck-' + (($digest[0..11] | ForEach-Object { $_.ToString('x2') }) -join '')
$helper = Join-Path $PSScriptRoot '../../src-tauri/scripts/manage-windows-service.ps1'
$request = @{ action='install'; name=$name; ownerSid=$ownerSid; executable=(Resolve-Path -LiteralPath $Executable).Path; dataDir=$data; resources=(Resolve-Path -LiteralPath $Resources).Path; enabled=$false; readPaths=@($models); writePaths=@($models) }
function Manage([string]$Action, [bool]$Enabled=$false) {
    $request.action = $Action
    $request.enabled = $Enabled
    $base64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(($request | ConvertTo-Json -Depth 8)))
    # A separate process reproduces the helper's actual `exit` semantics.
    & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $helper -RequestBase64 $base64
    if ($LASTEXITCODE -ne 0) { throw "Runner helper '$Action' failed with code $LASTEXITCODE" }
}
function Read-Exactly([IO.Stream]$Stream, [int]$Count) {
    $buffer = New-Object byte[] $Count
    $offset = 0
    while ($offset -lt $Count) {
        $pending = $Stream.ReadAsync($buffer, $offset, $Count-$offset)
        if (-not $pending.Wait(20000)) { throw 'The runner control reply timed out' }
        $read = $pending.Result
        if ($read -eq 0) { throw 'The service closed its control channel before replying' }
        $offset += $read
    }
    return ,$buffer
}
function Control([string]$Method) {
    $pipe = New-Object IO.Pipes.NamedPipeClientStream('.', "$name-control-v1", [IO.Pipes.PipeDirection]::InOut, [IO.Pipes.PipeOptions]::Asynchronous, [Security.Principal.TokenImpersonationLevel]::Identification)
    try {
        $pipe.Connect(15000)
        $body = [Text.Encoding]::UTF8.GetBytes((@{version=1;method=$Method;params=@{}} | ConvertTo-Json -Compress))
        $prefix = [BitConverter]::GetBytes([Net.IPAddress]::HostToNetworkOrder([int]$body.Length))
        $pipe.Write($prefix,0,4); $pipe.Write($body,0,$body.Length); $pipe.Flush()
        $size = [Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32((Read-Exactly $pipe 4),0))
        if ($size -le 0 -or $size -gt 8388608) { throw 'Invalid runner reply frame length' }
        $reply = [Text.Encoding]::UTF8.GetString((Read-Exactly $pipe $size)) | ConvertFrom-Json
        if ($reply.version -ne 1 -or $reply.error) { throw "Runner control failed: $($reply.error)" }
        return $reply.result
    } finally { $pipe.Dispose() }
}
try {
    Manage install
    $service = Get-Service -Name $name
    if ($service.Status -ne 'Stopped') { throw 'Installation must not start inference' }
    $native = Get-CimInstance Win32_Service -Filter "Name='$name'"
    if ($native.StartName -ne "NT SERVICE\$name" -or $native.StartMode -ne 'Manual') { throw 'The service must be manual by default and use its passwordless virtual account' }
    $security = & "$env:SystemRoot\System32\sc.exe" sdshow $name
    $sddl = ($security | Where-Object { $_ -match '^[OGDS]:' } | Select-Object -First 1)
    $descriptor = New-Object Security.AccessControl.RawSecurityDescriptor($sddl)
    $controller = @($descriptor.DiscretionaryAcl | Where-Object { $_.SecurityIdentifier.Value -eq $ownerSid })
    if ($controller.Count -ne 1 -or $controller[0].AccessMask -ne 0x20035) { throw 'Controller service rights must be limited to query, start, stop and read-control' }
    Manage access
    Start-Service -Name $name
    $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    $ping = Control ping
    if ($ping.pid -ne (Get-CimInstance Win32_Service -Filter "Name='$name'").ProcessId) { throw 'The control channel does not belong to the SCM process' }
    Control stop_runner | Out-Null
    $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    Manage startup $true
    if ((Get-CimInstance Win32_Service -Filter "Name='$name'").StartMode -ne 'Auto') { throw 'Before-login startup was not enabled' }
    if ((Get-Service -Name $name).Status -ne 'Stopped') { throw 'Changing startup must not implicitly start a stopped service' }
    Manage startup $false
    if ((Get-CimInstance Win32_Service -Filter "Name='$name'").StartMode -ne 'Manual') { throw 'Before-login startup was not disabled' }
    Start-Service -Name $name
    $service.WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    Control ping | Out-Null
    Stop-Service -Name $name
    $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    # Release native ServiceController handles before requesting DeleteService.
    $service.Dispose(); $service = $null
    [GC]::Collect(); [GC]::WaitForPendingFinalizers()
    Manage remove
    if (Get-Service -Name $name -ErrorAction SilentlyContinue) { throw 'Runner service removal did not finish' }
    if (-not (Test-Path -LiteralPath $sourceSentinel) -or -not (Test-Path -LiteralPath $request.executable)) { throw 'Service removal must retain models and application source/build files' }
    Write-Output 'PASS: Windows install, scoped controls, named-pipe authentication, Start/Stop, before-login startup and removal'
} finally {
    if ($service) { $service.Dispose() }
    if (Get-Service -Name $name -ErrorAction SilentlyContinue) { Manage remove }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}

# Invoked by Llama Deck, with a base64 JSON request. Never accepts a password.
# Install/remove/startup-type changes run under the Windows UAC consent dialog;
# normal Start/Stop use the service's scoped DACL instead.
param([Parameter(Mandatory=$true)][string]$RequestBase64)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$request = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($RequestBase64)) | ConvertFrom-Json
function Invoke-Sc([string[]]$ScArguments) {
    $output = & "$env:SystemRoot\System32\sc.exe" @ScArguments 2>&1
    if ($LASTEXITCODE -ne 0) { throw ($output -join "`n") }
}
function Add-PathAccess([string]$Path, [string]$Sid, [string]$Permission) {
    if (-not (Test-Path -LiteralPath $Path)) { return }
    $item = Get-Item -Force -LiteralPath $Path
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Service paths must not be Windows reparse points: $Path" }
    $acl = Get-Acl -LiteralPath $Path
    $identity = New-Object Security.Principal.SecurityIdentifier($Sid)
    $needed = [Security.AccessControl.FileSystemRights]$Permission
    # Start never rewrites an installation ACL already granting the requested
    # rights. In particular a standard user cannot rewrite Program Files ACLs.
    foreach ($existingRule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        $inheritedByChildren = -not $item.PSIsContainer -or (($existingRule.InheritanceFlags -band [Security.AccessControl.InheritanceFlags]'ContainerInherit,ObjectInherit') -eq [Security.AccessControl.InheritanceFlags]'ContainerInherit,ObjectInherit')
        if ($existingRule.IdentityReference.Value -eq $Sid -and $existingRule.AccessControlType -eq 'Allow' -and (($existingRule.FileSystemRights -band $needed) -eq $needed) -and $inheritedByChildren) { return }
    }
    if ($Permission -eq 'Modify' -and $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $ownerSid) { throw "Choose a writable data/download folder owned by your Windows account: $Path" }
    if ($item.PSIsContainer) {
        $rule = New-Object Security.AccessControl.FileSystemAccessRule($identity, $Permission, 'ContainerInherit,ObjectInherit', 'None', 'Allow')
    } else {
        $rule = New-Object Security.AccessControl.FileSystemAccessRule($identity, $Permission, 'Allow')
    }
    $acl.SetAccessRule($rule)
    Set-Acl -LiteralPath $Path -AclObject $acl
}
function Get-ServiceSid([string]$Name) {
    return (New-Object Security.Principal.NTAccount("NT SERVICE\$Name")).Translate([Security.Principal.SecurityIdentifier]).Value
}
$name = [string]$request.name
if ($name -notmatch '^LlamaDeck-[a-f0-9]{24}$') { throw 'Invalid Llama Deck service identity' }
$ownerSid = [string]$request.ownerSid
if ($ownerSid -notmatch '^S-1-5-21-(\d+-){3}\d+$' -and $ownerSid -notmatch '^S-1-12-1-(\d+-){3}\d+$') { throw 'The controller must be a local, domain or Microsoft Entra user account' }
$action = [string]$request.action
$service = Get-Service -Name $name -ErrorAction SilentlyContinue
if ($action -eq 'access') {
    if (-not $service) { throw 'Install the runner service before granting its model access' }
    $serviceSid = Get-ServiceSid $name
    Add-PathAccess ([string]$request.dataDir) $serviceSid 'Modify'
    Add-PathAccess ([string]$request.resources) $serviceSid 'ReadAndExecute'
    Add-PathAccess ([string]$request.executable) $serviceSid 'ReadAndExecute'
    foreach ($path in $request.readPaths) { Add-PathAccess ([string]$path) $serviceSid 'ReadAndExecute' }
    foreach ($path in $request.writePaths) { Add-PathAccess ([string]$path) $serviceSid 'Modify' }
    exit 0
}
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) { throw 'Windows administrator approval is required for this service configuration change' }
if ($action -eq 'remove') {
    if ($service) {
        if ($service.Status -ne 'Stopped') { Stop-Service -Name $name -Force; $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30)) }
        Invoke-Sc -ScArguments @('delete', $name)
    }
    exit 0
}
if ($action -eq 'startup') {
    if (-not $service) { throw 'The runner service is not installed' }
    $startup = if ($request.enabled) { 'auto' } else { 'demand' }
    Invoke-Sc -ScArguments @('config', $name, 'start=', $startup)
    exit 0
}
if ($action -ne 'install') { throw 'Unknown Windows service operation' }
# Installation may repair the same account's known service, never replace a
# service owned by a different identity or start an arbitrary LocalSystem image.
$exe = [string]$request.executable
$data = [string]$request.dataDir
$resources = [string]$request.resources
foreach ($path in @($exe, $data, $resources)) {
    if (-not [IO.Path]::IsPathRooted($path) -or $path -match '["\r\n]') { throw 'Service paths must be absolute and must not contain quotation marks or newlines' }
    if (-not (Test-Path -LiteralPath $path)) { throw "A required runner path is unavailable: $path" }
}
$account = "NT SERVICE\$name"
$binaryPath = '"{0}" --headless --windows-service --service-name {1} --owner-sid {2} --data-dir "{3}" --resources "{4}"' -f $exe, $name, $ownerSid, $data.TrimEnd('\'), $resources.TrimEnd('\')
$created = $false
$existing = $null
$previousSddl = $null
$previousPrivileges = $null
try {
    if ($service) {
        $existing = Get-CimInstance Win32_Service -Filter "Name='$name'"
        if ($existing.StartName -ne $account) { throw 'Refusing to replace a service that uses a different Windows account' }
        if ($service.Status -ne 'Stopped') { throw 'Stop the existing runner before repairing its installation' }
        $previousSddl = ((& "$env:SystemRoot\System32\sc.exe" sdshow $name) | Where-Object { $_ -match '^[OGDS]:' } | Select-Object -First 1)
        if ($LASTEXITCODE -ne 0 -or -not $previousSddl) { throw 'Cannot snapshot the runner service permissions before repair' }
        $privilegeOutput = & "$env:SystemRoot\System32\sc.exe" qprivs $name
        if ($LASTEXITCODE -ne 0) { throw 'Cannot snapshot the runner service privileges before repair' }
        $previousPrivileges = @([Regex]::Matches(($privilegeOutput -join "`n"), 'Se[A-Za-z]+Privilege') | ForEach-Object { $_.Value }) -join '/'
        if (-not $previousPrivileges) { throw 'The existing service privilege configuration is not recognized; repair was not started' }
        $changed = Invoke-CimMethod -InputObject $existing -MethodName Change -Arguments @{ PathName = $binaryPath; StartName = $account }
        if ($changed.ReturnValue -ne 0) { throw "Windows could not repair the runner service (code $($changed.ReturnValue))" }
    } else {
        # A virtual account requires a NULL password, not an empty credential.
        # Use the native API explicitly so no cmdlet can prompt for or persist
        # a personal account password, and paths retain their exact quoting.
        Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class LlamaDeckServiceInstaller {
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr OpenSCManager(string machine, string database, uint access);
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr CreateService(IntPtr manager, string name, string display, uint access, uint type, uint start, uint error, string path, string group, IntPtr tag, string dependencies, string account, string password);
    [DllImport("advapi32.dll")] static extern bool CloseServiceHandle(IntPtr handle);
    public static void Create(string name, string display, string path, string account) {
        IntPtr manager = OpenSCManager(null, null, 2);
        if(manager == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        try {
            IntPtr service = CreateService(manager, name, display, 0xF01FF, 16, 3, 1, path, null, IntPtr.Zero, null, account, null);
            if(service == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
            CloseServiceHandle(service);
        } finally { CloseServiceHandle(manager); }
    }
}
'@
        [LlamaDeckServiceInstaller]::Create($name, "Llama Deck runner ($($name.Substring(10,6)))", $binaryPath, $account)
        $created = $true
    }
    Invoke-Sc -ScArguments @('sidtype', $name, 'unrestricted')
    # Inference never gets LocalSystem or service-token impersonation rights.
    Invoke-Sc -ScArguments @('privs', $name, 'SeChangeNotifyPrivilege')
    # Controller gets QueryConfig, QueryStatus, Start, Stop and ReadControl only.
    # In particular SERVICE_CHANGE_CONFIG is not delegated: it changes the image
    # and account, not only the before-login startup type.
    $sddl = 'D:(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCRPWPRC;;;{0})' -f $ownerSid
    Invoke-Sc -ScArguments @('sdset', $name, $sddl)
    $serviceSid = Get-ServiceSid $name
    Add-PathAccess $data $serviceSid 'Modify'
    Add-PathAccess $resources $serviceSid 'ReadAndExecute'
    Add-PathAccess $exe $serviceSid 'ReadAndExecute'
    foreach ($path in $request.readPaths) { Add-PathAccess ([string]$path) $serviceSid 'ReadAndExecute' }
    foreach ($path in $request.writePaths) { Add-PathAccess ([string]$path) $serviceSid 'Modify' }
    # The Windows loader must also traverse the executable directory and read
    # runtime DLLs next to the app; no write permission is granted there.
    Add-PathAccess ([IO.Path]::GetDirectoryName($exe)) $serviceSid 'ReadAndExecute'
} catch {
    $originalError = $_
    try {
        if ($created) {
            Invoke-Sc -ScArguments @('delete', $name)
        } elseif ($existing -and $previousSddl -and $previousPrivileges) {
            $restored = Invoke-CimMethod -InputObject $existing -MethodName Change -Arguments @{ PathName = $existing.PathName; StartName = $existing.StartName }
            if ($restored.ReturnValue -ne 0) { throw "Cannot restore the previous runner image (code $($restored.ReturnValue))" }
            Invoke-Sc -ScArguments @('privs', $name, $previousPrivileges)
            Invoke-Sc -ScArguments @('sdset', $name, $previousSddl)
        }
    } catch {
        Write-Error -ErrorAction Continue "Runner setup failed and Windows could not confirm rollback: $($_.Exception.Message). Original error: $($originalError.Exception.Message)"
        exit 75
    }
    throw $originalError
}
# Installation intentionally does not call Start-Service.

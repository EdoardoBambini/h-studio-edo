# Isolated native SCM/bootstrap/normal-user-owner verification. Requires an
# elevated Windows test account; never changes a real hStudio installation.
param([string]$Executable,[string]$Resources,[switch]$PermissionsOnly,[string]$Bootstrap,[string]$Session0Script,[string]$ModelPath,[string]$EvidencePath)
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
if(-not([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){throw 'The isolated Windows startup test requires administrator approval'}
$ownerSid=$identity.User.Value
$root=Join-Path ([IO.Path]::GetTempPath()) ('h-studio-service-smoke-'+[Guid]::NewGuid().ToString('N'))
$data=Join-Path $root 'User data with spaces'
$models=Join-Path $root 'Models with spaces'
New-Item -ItemType Directory -Path $data,$models|Out-Null
foreach($path in @($root,$data,$models)){$acl=Get-Acl -LiteralPath $path;$acl.SetOwner($identity.User);Set-Acl -LiteralPath $path -AclObject $acl}
try {
if(-not $Bootstrap){
 $vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
 $vs=& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
 if(-not $vs){throw 'Visual C++ tools are needed to compile the isolated bootstrap fixture'}
 $source=(Resolve-Path (Join-Path $PSScriptRoot '../../src-tauri/src/service/windows_bootstrap.cpp')).Path
 $Bootstrap=Join-Path $root 'h-studio-bootstrap.exe'
 $vcvars=Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
 $compile='call "'+$vcvars+'" >nul && cl.exe /nologo /O2 /MT /GS /guard:cf /std:c++17 /EHsc /DUNICODE /D_UNICODE "'+$source+'" /Fe:"'+$Bootstrap+'" /Fo:"'+(Join-Path $root 'bootstrap.obj')+'" /Fd:"'+(Join-Path $root 'bootstrap.pdb')+'" /link /SUBSYSTEM:WINDOWS /DYNAMICBASE /NXCOMPAT /GUARD:CF /DEPENDENTLOADFLAG:0x800 advapi32.lib secur32.lib userenv.lib user32.lib shell32.lib ole32.lib kernel32.lib'
 & $env:ComSpec /d /s /c $compile
 if($LASTEXITCODE -ne 0){throw 'The isolated native bootstrap did not compile'}
}
if($PermissionsOnly){
 $Resources=Join-Path $root 'Runtime resources';New-Item -ItemType Directory -Path $Resources|Out-Null
 $Executable=Join-Path $root 'worker.exe'
 $fixture=Join-Path $root 'worker.cs'
 [IO.File]::WriteAllText($fixture,@'
using System;
using System.IO;
using System.Text;
using System.Security.Principal;
using System.Runtime.InteropServices;
using System.Threading;
public static class Worker {
 [DllImport("advapi32.dll",SetLastError=true)]static extern IntPtr OpenSCManager(string machine,string database,uint access);
 [DllImport("advapi32.dll",CharSet=CharSet.Unicode,SetLastError=true)]static extern IntPtr OpenService(IntPtr manager,string name,uint access);
 [DllImport("advapi32.dll")]static extern bool CloseServiceHandle(IntPtr handle);
 public static void Main(string[] args){
  string data=null,name=null;for(int i=0;i+1<args.Length;i++){if(args[i]=="--data-dir")data=args[++i];else if(args[i]=="--service-name")name=args[++i];}
  if(data==null||name==null)throw new Exception("Missing fixture scope");
  var identity=WindowsIdentity.GetCurrent();bool admin=new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
  File.WriteAllText(Path.Combine(data,"worker.txt"),identity.User.Value+"\n"+identity.Name+"\n"+Environment.GetFolderPath(Environment.SpecialFolder.UserProfile)+"\n"+admin+"\n"+System.Diagnostics.Process.GetCurrentProcess().Id);
  if(admin)throw new Exception("Provider unexpectedly has administrator rights");
  File.WriteAllText(Path.Combine(data,"user-created.txt"),"normal-user file");
  IntPtr manager=OpenSCManager(null,null,1);if(manager==IntPtr.Zero)throw new Exception("Cannot open SCM");
  try{IntPtr controls=OpenService(manager,name,0x35);if(controls==IntPtr.Zero)throw new Exception("Owner cannot query/start/stop its bootstrap");CloseServiceHandle(controls);IntPtr configure=OpenService(manager,name,2);if(configure!=IntPtr.Zero){CloseServiceHandle(configure);throw new Exception("Normal owner unexpectedly has SERVICE_CHANGE_CONFIG");}}finally{CloseServiceHandle(manager);}
  File.WriteAllText(Path.Combine(data,"ready.txt"),"ready");
  while(true)Thread.Sleep(500);
 }
}
'@)
 $framework=Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319'
 & (Join-Path $framework 'csc.exe') /nologo /target:exe "/out:$Executable" $fixture
 if($LASTEXITCODE -ne 0){throw 'The normal-user fixture did not compile'}
}elseif(-not $Executable -or -not $Resources){throw 'Supply the built app and Windows resources'}
$Executable=(Resolve-Path -LiteralPath $Executable).Path
$Resources=(Resolve-Path -LiteralPath $Resources).Path
$Bootstrap=(Resolve-Path -LiteralPath $Bootstrap).Path
$sha=[Security.Cryptography.SHA256]::Create()
$digest=$sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($ownerSid+[char]0+$data.ToLowerInvariant()))
$name='HStudio-'+(($digest[0..11]|ForEach-Object{$_.ToString('x2')})-join '')
$stage=Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) ('hStudio\Services\'+$name)
$helper=(Resolve-Path (Join-Path $PSScriptRoot '../../src-tauri/scripts/manage-windows-service.ps1')).Path
$sentinel=Join-Path $models 'preserve.gguf';[IO.File]::WriteAllText($sentinel,'keep user model bytes')
$before=(Get-Acl -LiteralPath $models).Sddl
# Explicit isolated defaults keep the app constructor out of real user data.
$reservation=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
$reservation.Start();$apiPort=$reservation.LocalEndpoint.Port;$reservation.Stop()
$settings=@{modelDirectories=@($models);modelProfiles=@();downloadDirectory=$models;device='none';gpuLayers='0';runnerBeforeLogin=$true;runnerAutostart=$false;appAutostart=$false;apiPort=$apiPort;lanAccess=@{enabled=$false};sshAccess=@{enabled=$false};remoteChat=@{enabled=$false;tailscaleEnabled=$false}}
[IO.File]::WriteAllText((Join-Path $data 'settings.json'),($settings|ConvertTo-Json -Depth 9))
# Reproduce an elevated desktop's first run: NTFS owner may be Administrators,
# while the private store must explicitly grant the actual user SID. The later
# normal-token provider must reopen and update this same store successfully.
if(-not $PermissionsOnly){
 $connections=Join-Path $data 'agent/connections'
 New-Item -ItemType Directory -Path $connections -Force|Out-Null
 $store=Join-Path $connections 'models.json';[IO.File]::WriteAllText($store,'[]')
 foreach($path in @($connections,$store)){
  $directory=Test-Path -LiteralPath $path -PathType Container
  $acl=if($directory){New-Object Security.AccessControl.DirectorySecurity}else{New-Object Security.AccessControl.FileSecurity}
  $acl.SetOwner((New-Object Security.Principal.SecurityIdentifier('S-1-5-32-544')))
  $acl.SetAccessRuleProtection($true,$false)
  foreach($sid in @($ownerSid,'S-1-5-18')){$principal=New-Object Security.Principal.SecurityIdentifier($sid);$rule=if($directory){New-Object Security.AccessControl.FileSystemAccessRule($principal,'FullControl','ContainerInherit,ObjectInherit','None','Allow')}else{New-Object Security.AccessControl.FileSystemAccessRule($principal,'FullControl','Allow')};$acl.AddAccessRule($rule)}
  Set-Acl -LiteralPath $path -AclObject $acl
 }
}
$bytes=[IO.File]::ReadAllBytes($Bootstrap)
$request=@{action='install';operationId=[Guid]::NewGuid().ToString();name=$name;ownerSid=$ownerSid;executable=('\\?\'+[IO.Path]::GetFullPath($Executable));dataDir=$data;resources=('\\?\'+[IO.Path]::GetFullPath($Resources));enabled=$false;bootstrapBase64=[Convert]::ToBase64String($bytes);bootstrapSha256=[BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-','').ToLowerInvariant()}
function Invoke-Helper{
 $json=[Text.Encoding]::UTF8.GetBytes(($request|ConvertTo-Json -Depth 8 -Compress))
 $path=Join-Path $root ('windows-request-'+[Guid]::NewGuid().ToString()+'.json')
 [IO.File]::WriteAllBytes($path,$json)
 $acl=New-Object Security.AccessControl.FileSecurity;$acl.SetOwner($identity.User);$acl.SetAccessRuleProtection($true,$false)
 foreach($sid in @($ownerSid,'S-1-5-18','S-1-5-32-544')){$principal=New-Object Security.Principal.SecurityIdentifier($sid);$right=if($sid -eq $ownerSid){'FullControl'}else{'Read'};$acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($principal,$right,'Allow')))}
 Set-Acl -LiteralPath $path -AclObject $acl
 try{& $helper -RequestBase64 ([Convert]::ToBase64String($json)) -RequestPath $path}finally{Remove-Item -LiteralPath $path -Force}
}
function Wait-Ready{
 $deadline=[DateTime]::UtcNow.AddSeconds(40)
 $lastControlError=''
 while([DateTime]::UtcNow -lt $deadline){
  if($PermissionsOnly){if(Test-Path -LiteralPath (Join-Path $data 'ready.txt')){return}}
  else{try{$reply=Control 'ping' @{};if($reply){return}}catch{$lastControlError=$_.Exception.ToString()}}
  $service=Get-Service -Name $name
  if($service.Status -eq 'Stopped'){$errorPath=Join-Path $stage 'last-error.txt';$detail=if(Test-Path -LiteralPath $errorPath){[IO.File]::ReadAllText($errorPath)}else{'No native diagnostic'};throw "The isolated bootstrap stopped: $detail"}
  Start-Sleep -Milliseconds 200
 }
 $processes=Get-CimInstance Win32_Process|Where-Object{$_.Name -eq 'h-studio.exe'}|Select-Object ProcessId,ParentProcessId,SessionId,CommandLine
 $pipes=@(Get-ChildItem '\\.\pipe\'|Where-Object{$_.Name -like '*HStudio*'}|ForEach-Object{$_.Name})
 throw ('The isolated provider did not become ready. Last control error: '+$lastControlError+' Processes: '+($processes|ConvertTo-Json -Compress)+' Pipes: '+($pipes-join ','))
}
function Wait-ControlTask($Task,[Diagnostics.Stopwatch]$Clock,[int]$Budget){
 $remaining=$Budget-[int]$Clock.ElapsedMilliseconds
 if($remaining -le 0 -or -not $Task.Wait($remaining)){throw 'The isolated provider control request timed out'}
 return $Task.GetAwaiter().GetResult()
}
function Read-ControlBytes([IO.Stream]$Pipe,[byte[]]$Bytes,[Diagnostics.Stopwatch]$Clock,[int]$Budget){
 $offset=0
 while($offset -lt $Bytes.Length){
  $count=Wait-ControlTask ($Pipe.ReadAsync($Bytes,$offset,$Bytes.Length-$offset)) $Clock $Budget
  if($count -le 0){throw 'Truncated native reply'}
  $offset+=$count
 }
}
function Control([string]$Method,$Parameters){
 $pipe=[IO.Pipes.NamedPipeClientStream]::new('.',($name+'-control-v1'),[IO.Pipes.PipeDirection]::InOut,[IO.Pipes.PipeOptions]::Asynchronous,[Security.Principal.TokenImpersonationLevel]::Identification)
 try{
  $pipe.Connect(1000)
  $clock=[Diagnostics.Stopwatch]::StartNew()
  $budget=if($Method -in @('start_runner','stop_runner','shutdown_owner')){185000}else{5000}
  $payload=[Text.Encoding]::UTF8.GetBytes((@{version=1;method=$Method;params=$Parameters}|ConvertTo-Json -Depth 9 -Compress))
  if($payload.Length -gt 2097152){throw 'The isolated control request exceeds its frame limit'}
  $length=[BitConverter]::GetBytes([uint32]$payload.Length);[Array]::Reverse($length)
  [byte[]]$frame=$length+$payload
  Wait-ControlTask ($pipe.WriteAsync($frame,0,$frame.Length)) $clock $budget|Out-Null
  Wait-ControlTask ($pipe.FlushAsync()) $clock $budget|Out-Null
  $size=New-Object byte[] 4
  Read-ControlBytes $pipe $size $clock $budget
  [Array]::Reverse($size);$replyLength=[BitConverter]::ToUInt32($size,0)
  if($replyLength -eq 0 -or $replyLength -gt 16777216){throw 'The isolated provider reply exceeds its frame limit'}
  $bytes=New-Object byte[] $replyLength
  Read-ControlBytes $pipe $bytes $clock $budget
  $reply=[Text.Encoding]::UTF8.GetString($bytes)|ConvertFrom-Json
  if($reply.error){throw $reply.error};return $reply.result
 }finally{$pipe.Dispose()}
}
function Test-EmptyInference{
 # A responsive owner is not proof of ready inference. Use the same RPC as
 # desktop Start, then verify both its state and the actual local API.
 $owner=Control 'ping' @{}
 for($cycle=0;$cycle -lt 2;$cycle++){
  Control 'start_runner' @{}|Out-Null
  if(-not(Control 'get_runner_status' @{}).active){throw 'Start returned before Windows inference was active'}
  $catalog=Invoke-RestMethod -Uri ('http://127.0.0.1:'+$apiPort+'/v1/models') -TimeoutSec 10
  if(-not($catalog.PSObject.Properties.Name -contains 'data') -or @($catalog.data).Count -ne 0){throw 'The isolated Windows inference API did not expose its empty catalog'}
  Control 'stop_runner' @{}|Out-Null
  if((Control 'get_runner_status' @{}).active){throw 'Windows inference remained active after Stop'}
  if((Control 'ping' @{}).pid -ne $owner.pid){throw 'Stopping inference replaced the before-login control owner'}
 }
}
function Test-ControlFraming{
 if(-not ('HStudioPartialReadStream' -as [type])){Add-Type -TypeDefinition @'
using System.IO;
using System.Threading;
using System.Threading.Tasks;
public sealed class HStudioPartialReadStream : MemoryStream {
 public HStudioPartialReadStream(byte[] bytes) : base(bytes) {}
 public override Task<int> ReadAsync(byte[] bytes,int offset,int count,CancellationToken token) {
  return base.ReadAsync(bytes,offset,System.Math.Min(1,count),token);
 }
}
'@
 }
 $partial=[HStudioPartialReadStream]::new([byte[]](1,2,3,4))
 try{
  $header=New-Object byte[] 4
  Read-ControlBytes $partial $header ([Diagnostics.Stopwatch]::StartNew()) 1000
  if([BitConverter]::ToString($header) -ne '01-02-03-04'){throw 'Fragmented control headers must be read completely'}
  $truncated=$false
  try{Read-ControlBytes $partial $header ([Diagnostics.Stopwatch]::StartNew()) 1000}catch{if($_.Exception.Message -like '*Truncated native reply*'){$truncated=$true}else{throw}}
  if(-not $truncated){throw 'An incomplete control reply must be rejected'}
 }finally{$partial.Dispose()}
 $pending=[Threading.Tasks.TaskCompletionSource[int]]::new()
 $clock=[Diagnostics.Stopwatch]::StartNew();$timedOut=$false
 try{Wait-ControlTask $pending.Task $clock 50|Out-Null}catch{if($_.Exception.Message -like '*control request timed out*'){$timedOut=$true}else{throw}}finally{$pending.TrySetResult(0)|Out-Null}
 if(-not $timedOut -or $clock.Elapsed.TotalSeconds -gt 3){throw 'An unresponsive control request must time out promptly'}
}
try{
 Test-ControlFraming
 # A request cannot claim another user just by changing its JSON SID/name.
 # The native request handle must actually be owned by that same account.
 $fakeOwner=$ownerSid.Substring(0,$ownerSid.LastIndexOf('-')+1)+'4294967294'
 $fakeDigest=$sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($fakeOwner+[char]0+$data.ToLowerInvariant()))
 $fakeName='HStudio-'+(($fakeDigest[0..11]|ForEach-Object{$_.ToString('x2')})-join '')
 $request.ownerSid=$fakeOwner;$request.name=$fakeName
 $rejected=$false
 try{Invoke-Helper}catch{if($_.Exception.Message -like '*another Windows account*'){$rejected=$true}else{throw}}
 if(-not $rejected -or (Get-Service -Name $fakeName -ErrorAction SilentlyContinue)){throw 'Startup setup accepted a forged owner identity'}
 $request.ownerSid=$ownerSid;$request.name=$name
 Invoke-Helper
 $native=Get-CimInstance Win32_Service -Filter "Name='$name'"
 if($native.StartName -ne 'LocalSystem' -or $native.StartMode -ne 'Manual'){throw 'The fixed bootstrap registration is wrong'}
 $descriptor=(Get-Acl -LiteralPath $stage)
 if($descriptor.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin @('S-1-5-18','S-1-5-32-544')){throw 'The bootstrap stage is not administratively owned'}
 $request.action='startup';$request.enabled=$true;Invoke-Helper
 if((Get-CimInstance Win32_Service -Filter "Name='$name'").StartMode -ne 'Auto'){throw 'Startup was not enabled'}
 $request.enabled=$false;Invoke-Helper
 Start-Service -Name $name;Wait-Ready
 if($PermissionsOnly){$facts=[IO.File]::ReadAllLines((Join-Path $data 'worker.txt'));if($facts[0] -ne $ownerSid -or $facts[3] -ne 'False'){throw 'Worker identity or privilege is wrong'};if($facts[2] -ne $env:USERPROFILE){throw 'Worker default home differs from the desktop user'}}
 else{Test-EmptyInference;if($Session0Script){. $Session0Script;Test-HStudioSession0Gpu -Name $name -ModelPath $ModelPath -EvidencePath $EvidencePath;if(Get-Command Test-HStudioSession0Agent -ErrorAction SilentlyContinue){New-Item -ItemType Directory -Path (Join-Path $root 'Agent project') -Force|Out-Null;Test-HStudioSession0Agent -Name $name -ProjectPath (Join-Path $root 'Agent project') -EvidencePath ([IO.Path]::Combine([IO.Path]::GetDirectoryName($EvidencePath),'session0-agent-evidence.json')) -Resources $Resources}};$reply=Control 'get_settings' @{};if($reply.downloadDirectory -ne $models){throw 'The owner used a different data directory'};Control 'shutdown_owner' @{}|Out-Null}
 $service=Get-Service -Name $name
 if($service.Status -ne 'Stopped'){Stop-Service -Name $name;$service.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(30))}
 # Graceful shutdown/explicit Stop must not trigger crash recovery after its
 # initial five-second restart delay.
 Start-Sleep -Seconds 6
 if((Get-Service -Name $name).Status -ne 'Stopped'){throw 'A stopped provider was restarted by crash recovery'}
 foreach($file in @('worker.txt','ready.txt')){Remove-Item -LiteralPath (Join-Path $data $file) -Force -ErrorAction SilentlyContinue}
 Start-Service -Name $name;Wait-Ready
 if(-not $PermissionsOnly){if(-not $Session0Script){Test-EmptyInference};Control 'shutdown_owner' @{}|Out-Null}
 $request.action='remove';Invoke-Helper
 if((Get-Service -Name $name -ErrorAction SilentlyContinue) -or (Test-Path -LiteralPath $stage)){throw 'Startup uninstall left a service or protected bootstrap files'}
 if([IO.File]::ReadAllText($sentinel) -ne 'keep user model bytes' -or (Get-Acl -LiteralPath $models).Sddl -ne $before){throw 'Startup setup changed user model data or permissions'}
 Write-Output 'Native Windows bootstrap passed: fixed SYSTEM launcher, same-user non-admin owner, real home, scoped controls, empty-catalog inference readiness and repeated start/stop, automatic startup, complete removal and untouched model data/permissions.'
}finally{
 if((Get-Service -Name $name -ErrorAction SilentlyContinue) -or (Test-Path -LiteralPath $stage)){$request.action='remove';Invoke-Helper}
 if(Test-Path -LiteralPath $root){Remove-Item -LiteralPath $root -Recurse -Force}
}

}finally{if(Test-Path -LiteralPath $root){Remove-Item -LiteralPath $root -Recurse -Force}}

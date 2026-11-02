# Only startup setup/removal uses UAC. A tiny immutable SYSTEM bootstrap logs on
# the installing user without a password and starts the whole provider with a
# normal-user token. No user-folder ACL, account, credential or profile is made.
param([Parameter(Mandatory=$true)][string]$RequestBase64,[Parameter(Mandatory=$true)][string]$RequestPath)
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
$stageReady=$false
try {
$request=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($RequestBase64))|ConvertFrom-Json
$name=[string]$request.name
$ownerSid=[string]$request.ownerSid
if($name -notmatch '^HStudio-[a-f0-9]{24}$' -or $ownerSid -notmatch '^S-1-5-21-(\d+-){3}\d+$'){throw 'Startup before login requires a supported local or domain Windows account'}
$operationId=[string]$request.operationId
if($operationId -notmatch '^[0-9a-f-]{36}$'){throw 'Invalid startup operation identity'}
$action=[string]$request.action
if($action -notin @('install','remove','startup')){throw 'Invalid provider startup operation'}
$admin=([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if(-not $admin){throw 'Windows administrator approval is required for startup setup'}
function Plain-Path([string]$Path){
 # Tauri returns canonical Win32 drive paths with the extended-length prefix.
 # Normalize only that drive form; UNC and device namespaces remain rejected.
 if($Path.StartsWith('\\?\') -and $Path.Substring(4) -match '^[A-Za-z]:[\\/]'){$Path=$Path.Substring(4)}
 if($Path -notmatch '^[A-Za-z]:[\\/]' -or $Path -match '["\r\n]' -or $Path.StartsWith('\\')){throw 'Provider startup paths must be absolute local paths'}
 $value=[IO.Path]::GetFullPath($Path)
 $item=Get-Item -LiteralPath $value -Force -ErrorAction SilentlyContinue
 while($item){if($item.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Provider startup paths must not cross reparse points: $Path"};$parent=[IO.Path]::GetDirectoryName($item.FullName.TrimEnd('\'));if(-not $parent -or $parent -eq $item.FullName){break};$item=Get-Item -LiteralPath $parent -Force}
 return $value
}
# Bind the privileged request to its real, unelevated Windows owner. A caller
# cannot substitute another account's SID: it cannot create a file owned by that
# account, nor change that account's protected request bytes. Inspect the open
# handle rather than a second path lookup, and lock out replacement/writes.
Plain-Path $RequestPath|Out-Null
if([IO.Path]::GetFileName($RequestPath) -notmatch '^windows-request-[0-9a-f-]{36}\.json$'){throw 'Invalid provider setup request file'}
if(-not ('HStudioRequestFile' -as [type])){Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class HStudioRequestFile {
 [StructLayout(LayoutKind.Sequential)] struct Info {public uint attributes,createLow,createHigh,accessLow,accessHigh,writeLow,writeHigh,volume,sizeHigh,sizeLow,links,indexHigh,indexLow;}
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern SafeFileHandle CreateFile(string path,uint access,uint share,IntPtr security,uint mode,uint flags,IntPtr template);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetFileInformationByHandle(SafeFileHandle file,out Info info);
 public static SafeFileHandle Open(string path){var file=CreateFile(path,0x80000000,1,IntPtr.Zero,3,0x00200000,IntPtr.Zero);Info info;if(file.IsInvalid||!GetFileInformationByHandle(file,out info)||info.links!=1||(info.attributes&0x410)!=0){file.Dispose();throw new InvalidOperationException("The setup request must be a regular private file without links");}return file;}
}
'@}
$handle=[HStudioRequestFile]::Open($RequestPath)
$stream=New-Object IO.FileStream($handle,[IO.FileAccess]::Read)
try{
 if($stream.Length -gt 4194304){throw 'Provider setup request exceeds its size limit'}
 # Windows PowerShell uses .NET Framework's instance API; PowerShell 7
 # exposes the same handle-based check through FileSystemAclExtensions.
 if($PSVersionTable.PSEdition -eq 'Core'){
  Add-Type -AssemblyName System.IO.FileSystem.AccessControl
  $acl=[IO.FileSystemAclExtensions]::GetAccessControl($stream)
 }else{$acl=$stream.GetAccessControl()}
 if($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne $ownerSid){throw 'The provider setup request belongs to another Windows account'}
 $writeMask=[int64][Security.AccessControl.FileSystemRights]'Write,Delete,ChangePermissions,TakeOwnership'
 foreach($rule in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])){if($rule.AccessControlType -eq 'Allow' -and ([int64]$rule.FileSystemRights -band $writeMask) -ne 0 -and $rule.IdentityReference.Value -notin @($ownerSid,'S-1-5-18','S-1-5-32-544')){throw 'Another Windows account can change this setup request'}}
 $memory=New-Object IO.MemoryStream
 try{$stream.CopyTo($memory);if([Convert]::ToBase64String($memory.ToArray()) -cne $RequestBase64){throw 'The provider setup request changed during authorization'}}finally{$memory.Dispose()}
}finally{$stream.Dispose()}
$data=Plain-Path ([string]$request.dataDir)
$sha=[Security.Cryptography.SHA256]::Create()
$computed=[BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($ownerSid+[char]0+$data.ToLowerInvariant()))).Replace('-','').ToLowerInvariant().Substring(0,24)
if($name -ne 'HStudio-'+$computed){throw 'The startup identity does not match its owner and data directory'}
# Validate the ancestors before writing a SYSTEM executable or registering it.
# A parent with untrusted DeleteChild/owner/DACL rights could otherwise replace
# the protected stage before the bootstrap has a chance to validate itself.
$common=[Environment]::GetFolderPath('CommonApplicationData')
Plain-Path $common|Out-Null
$ancestor=Get-Item -LiteralPath $common -Force
$trustedOwners=@('S-1-5-18','S-1-5-32-544','S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
$ancestorWrites=[int64][Security.AccessControl.FileSystemRights]'Delete,DeleteSubdirectoriesAndFiles,ChangePermissions,TakeOwnership'
while($ancestor){
 $acl=Get-Acl -LiteralPath $ancestor.FullName
 if($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin $trustedOwners){throw 'The Windows common-data path is not owned by Windows or Administrators'}
 foreach($rule in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])){
  if(($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -ne 0){continue}
  if($rule.AccessControlType -eq 'Allow' -and ([int64]$rule.FileSystemRights -band $ancestorWrites) -ne 0 -and $rule.IdentityReference.Value -notin $trustedOwners){throw 'An ordinary account can replace the Windows common-data path; restore its standard permissions before enabling startup'}
 }
 $ancestor=$ancestor.Parent
}
$root=Join-Path $common 'hStudio'
$services=Join-Path $root 'Services'
$directory=Join-Path $services $name
$exePath=Join-Path $directory 'h-studio-bootstrap.exe'
$configPath=Join-Path $directory 'service.config'
$binary='"'+$exePath+'" --service-name '+$name
function Protected-Directory([string]$Path,[bool]$Create){
 Plain-Path $Path|Out-Null
 if(-not(Test-Path -LiteralPath $Path)){if(-not $Create){return}
  $acl=New-Object Security.AccessControl.DirectorySecurity
  $acl.SetAccessRuleProtection($true,$false)
  foreach($sid in @('S-1-5-18','S-1-5-32-544')){$principal=New-Object Security.Principal.SecurityIdentifier($sid);$acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($principal,'FullControl','ContainerInherit,ObjectInherit','None','Allow')))}
  $acl.SetOwner((New-Object Security.Principal.SecurityIdentifier('S-1-5-32-544')))
  if($PSVersionTable.PSEdition -eq 'Core'){
   [IO.FileSystemAclExtensions]::Create([IO.DirectoryInfo]::new($Path),$acl)
  }else{[IO.Directory]::CreateDirectory($Path,$acl)|Out-Null}
 }
 $item=Get-Item -LiteralPath $Path -Force
 if(-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Invalid protected bootstrap directory'}
 $acl=Get-Acl -LiteralPath $Path
 if($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin @('S-1-5-18','S-1-5-32-544')){throw 'The bootstrap directory is not owned by Windows or Administrators'}
 $writeMask=[int64][Security.AccessControl.FileSystemRights]'Write,Delete,DeleteSubdirectoriesAndFiles,ChangePermissions,TakeOwnership'
 foreach($rule in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])){if($rule.AccessControlType -eq 'Allow' -and ([int64]$rule.FileSystemRights -band $writeMask) -ne 0 -and $rule.IdentityReference.Value -notin @('S-1-5-18','S-1-5-32-544')){throw 'An ordinary account can change the protected bootstrap directory'}}
}
$create=$action -eq 'install'
Protected-Directory $root $create
Protected-Directory $services $create
Protected-Directory $directory $create
if(Test-Path -LiteralPath $directory){
 $acl=Get-Acl -LiteralPath $directory
 $principal=New-Object Security.Principal.SecurityIdentifier($ownerSid)
 $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($principal,'ReadAndExecute','ContainerInherit,ObjectInherit','None','Allow')))
 Set-Acl -LiteralPath $directory -AclObject $acl
 $stageReady=$true
 foreach($item in Get-ChildItem -LiteralPath $directory -File -Force|Where-Object{$_.Name -match '^setup-error-[0-9a-f-]{36}\.txt$'}){Plain-Path $item.FullName|Out-Null;Remove-Item -LiteralPath $item.FullName -Force}
}
$service=Get-Service -Name $name -ErrorAction SilentlyContinue
if($service){$native=Get-CimInstance Win32_Service -Filter "Name='$name'";if($native.StartName -ne 'LocalSystem' -or $native.PathName -cne $binary){throw 'A different Windows service uses this installation identity; remove that installation first'}}
if(-not(Test-Path -LiteralPath $directory)){if($service){throw 'The bootstrap files are missing; repair startup setup'};exit 0}
# Protected common-data lock serializes elevated setup across timeout/retries.
$lock=Join-Path $directory 'operation.lock'
Plain-Path $lock|Out-Null
try{$operation=[IO.File]::Open($lock,[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)}catch{throw 'Another provider startup operation is finishing; wait and retry'}
$removed=$false
try{
 if($action -eq 'remove'){
  if($service){if($service.Status -ne 'Stopped'){Stop-Service -Name $name -Force;$service.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(30))};$service.Dispose();$service=$null
   & "$env:SystemRoot\System32\sc.exe" delete $name|Out-Null;if($LASTEXITCODE -ne 0){throw 'Windows could not remove provider startup'}
   $deadline=[DateTime]::UtcNow.AddSeconds(15);while(Get-Service -Name $name -ErrorAction SilentlyContinue){if([DateTime]::UtcNow -ge $deadline){throw 'Windows is still releasing startup registration; close service-management windows and retry'};Start-Sleep -Milliseconds 150}
  }
  foreach($file in @('h-studio-bootstrap.exe','service.config','last-error.txt')){$path=Join-Path $directory $file;if(Test-Path -LiteralPath $path){Plain-Path $path|Out-Null;if((Get-Item -LiteralPath $path).PSIsContainer){throw 'Unexpected bootstrap artifact; files were retained'};$deleteDeadline=[DateTime]::UtcNow.AddSeconds(15);do{try{Remove-Item -LiteralPath $path -Force;break}catch{if([DateTime]::UtcNow -ge $deleteDeadline){throw};Start-Sleep -Milliseconds 100}}while($true)}}
  $removed=$true
  return
 }
 if($action -eq 'startup'){
  if(-not $service){throw 'The provider startup service is not installed'}
  Set-Service -Name $name -StartupType $(if($request.enabled){'Automatic'}else{'Manual'})
  return
 }
 if($service -and $service.Status -ne 'Stopped'){throw 'Stop the provider before repairing startup setup'}
 $source=Plain-Path ([string]$request.executable)
 $resources=Plain-Path ([string]$request.resources)
 if(-not(Test-Path -LiteralPath $source -PathType Leaf) -or -not(Test-Path -LiteralPath $resources -PathType Container) -or -not(Test-Path -LiteralPath $data -PathType Container)){throw 'The app, runtime and data folders must be available before startup setup'}
 $owner=New-Object Security.Principal.SecurityIdentifier($ownerSid)
 $bytes=[Convert]::FromBase64String([string]$request.bootstrapBase64)
 $digest=[BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-','').ToLowerInvariant()
 if($bytes.Length -lt 4096 -or $bytes.Length -gt 2097152 -or $digest -ne [string]$request.bootstrapSha256 -or $bytes[0] -ne 77 -or $bytes[1] -ne 90){throw 'The bundled Windows bootstrap failed verification'}
 $transaction=Join-Path $directory ('change-'+[Guid]::NewGuid().ToString('N'))
 New-Item -ItemType Directory -Path $transaction|Out-Null
 $created=$false;$oldNative=$native;$oldSddl=$null
 try{
  foreach($file in @('h-studio-bootstrap.exe','service.config')){$path=Join-Path $directory $file;if(Test-Path -LiteralPath $path){Plain-Path $path|Out-Null;Copy-Item -LiteralPath $path -Destination (Join-Path $transaction $file)}}
  $preparedExe=Join-Path $transaction 'prepared.exe'
  [IO.File]::WriteAllBytes($preparedExe,$bytes)
  $preparedConfig=Join-Path $transaction 'prepared.config'
  $stream=[IO.File]::Open($preparedConfig,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
  $writer=New-Object IO.BinaryWriter($stream)
  try{$writer.Write([Text.Encoding]::ASCII.GetBytes('HSTBOOT1'));foreach($field in @($name,$ownerSid,$source,$data,$resources)){$text=[string]$field;if(-not $text -or $text.Length -gt 32768 -or $text -match '[\r\n\x00]'){throw 'Invalid bootstrap configuration value'};$writer.Write([uint32]$text.Length);$writer.Write([Text.Encoding]::Unicode.GetBytes($text))};$writer.Flush();$stream.Flush($true)}finally{$writer.Dispose()}
  foreach($prepared in @($preparedExe,$preparedConfig)){$fileAcl=Get-Acl -LiteralPath $prepared;$fileAcl.SetOwner((New-Object Security.Principal.SecurityIdentifier('S-1-5-32-544')));Set-Acl -LiteralPath $prepared -AclObject $fileAcl}
  # Only this exact desktop account may read diagnostics/configuration. It may
  # never modify the launcher or arguments later executed by SYSTEM.
  $acl=Get-Acl -LiteralPath $directory
  $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($owner,'ReadAndExecute','ContainerInherit,ObjectInherit','None','Allow')))
  Set-Acl -LiteralPath $directory -AclObject $acl
  foreach($mapping in @(@($preparedExe,$exePath),@($preparedConfig,$configPath))){if(Test-Path -LiteralPath $mapping[1]){Remove-Item -LiteralPath $mapping[1] -Force};Move-Item -LiteralPath $mapping[0] -Destination $mapping[1]}
  if(-not $service){New-Service -Name $name -DisplayName ('hStudio provider ('+$name.Substring(8,6)+')') -BinaryPathName $binary -StartupType Manual|Out-Null;$created=$true}
  if($created){
   # The bootstrap has only the privileges required for a fixed S4U logon,
   # profile load and reduced child launch. No model/tool inherits this token.
   & "$env:SystemRoot\System32\sc.exe" privs $name 'SeTcbPrivilege/SeAssignPrimaryTokenPrivilege/SeIncreaseQuotaPrivilege/SeBackupPrivilege/SeRestorePrivilege/SeChangeNotifyPrivilege'|Out-Null
   if($LASTEXITCODE -ne 0){throw 'Could not restrict bootstrap privileges'}
   # Three bounded crash retries. The final no-op prevents an endless loop on
   # a permanent account/resource failure. Explicit Stop/exit0 never retries.
   & "$env:SystemRoot\System32\sc.exe" failure $name 'reset=' '86400' 'actions=' 'restart/5000/restart/15000/restart/60000/none/0'|Out-Null
   if($LASTEXITCODE -ne 0){throw 'Could not configure provider crash recovery'}
   & "$env:SystemRoot\System32\sc.exe" failureflag $name 1|Out-Null
   if($LASTEXITCODE -ne 0){throw 'Could not configure provider failure reporting'}
  }

  else{$oldSddl=((& "$env:SystemRoot\System32\sc.exe" sdshow $name)|Where-Object{$_ -match '^[OGDS]:'}|Select-Object -First 1)}
  $sddl='D:(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCRPWPRC;;;'+$ownerSid+')'
  & "$env:SystemRoot\System32\sc.exe" sdset $name $sddl|Out-Null;if($LASTEXITCODE -ne 0){throw 'Could not set owner-scoped provider controls'}
  Set-Service -Name $name -StartupType $(if($request.enabled){'Automatic'}else{'Manual'})
 }catch{
  $failure=$_
  try{
   if($created){& "$env:SystemRoot\System32\sc.exe" delete $name|Out-Null;if($LASTEXITCODE -ne 0){throw 'Could not roll back provider registration'}}
   elseif($oldNative){Set-Service -Name $name -StartupType $(if($oldNative.StartMode -eq 'Auto'){'Automatic'}elseif($oldNative.StartMode -eq 'Disabled'){'Disabled'}else{'Manual'});if($oldSddl){& "$env:SystemRoot\System32\sc.exe" sdset $name $oldSddl|Out-Null;if($LASTEXITCODE -ne 0){throw 'Could not restore provider controls'}}}
   foreach($file in @('h-studio-bootstrap.exe','service.config')){$path=Join-Path $directory $file;$backup=Join-Path $transaction $file;if(Test-Path -LiteralPath $path){Remove-Item -LiteralPath $path -Force};if(Test-Path -LiteralPath $backup){Move-Item -LiteralPath $backup -Destination $path}}
  }catch{Write-Error -ErrorAction Continue "Startup setup failed and rollback could not be confirmed: $($_.Exception.Message). Original failure: $($failure.Exception.Message)";exit 75}
  throw $failure
 }finally{if(Test-Path -LiteralPath $transaction){Remove-Item -LiteralPath $transaction -Recurse -Force}}
}finally{
 if($service){$service.Dispose()}
 $operation.Dispose()
 if($removed){Remove-Item -LiteralPath $lock -Force;[IO.Directory]::Delete($directory);foreach($parent in @($services,$root)){if(Test-Path -LiteralPath $parent){if(-not(Get-ChildItem -LiteralPath $parent -Force|Select-Object -First 1)){[IO.Directory]::Delete($parent)}}}}
}

}catch{
 $setupFailure=$_
 if($stageReady -and (Test-Path -LiteralPath $directory)){
  try{$path=Join-Path $directory ('setup-error-'+$operationId+'.txt');$bytes=[Text.Encoding]::UTF8.GetBytes($setupFailure.Exception.Message);$file=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read);try{$file.Write($bytes,0,[Math]::Min($bytes.Length,131072));$file.Flush($true)}finally{$file.Dispose()}}catch{}
 }
 throw $setupFailure
}

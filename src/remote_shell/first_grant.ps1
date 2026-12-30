# The interactive desktop can authenticate a client in its own sign-in.
# OpenSSH may run elevated in session zero, where even read-only process
# inspection is denied. Run only the installed first-grant receiver, as the
# same user with normal privileges. No trigger, login item or retry.
$ErrorActionPreference='Stop'
$ProgressPreference='SilentlyContinue'
$task=$null
$pipes=@()
$exit=1
$clock=[Diagnostics.Stopwatch]::StartNew()
function waitFor($t) {
 if(!$t.Wait([Math]::Max(1,39000-[int]$clock.ElapsedMilliseconds))){throw 'Windows grant transport timeout'}
}
try {
# Consume only the existing length-framed SSH input, bounded like the receiver.
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class GrantStream {
[DllImport("kernel32.dll")] public static extern uint WTSGetActiveConsoleSessionId();
[DllImport("kernel32.dll")] static extern IntPtr GetStdHandle(int n);
[DllImport("ntdll.dll")] static extern int NtQueryInformationFile(IntPtr h, [Out] IntPtr[] status, out uint mode, uint size, int info);
public static FileStream Open() {
var h=GetStdHandle(-10); uint mode;
if(NtQueryInformationFile(h,new IntPtr[2],out mode,4,16)!=0) throw new IOException("stdin mode unavailable");
return new FileStream(new SafeFileHandle(h,false),FileAccess.Read,1,(mode&48)==0);
}
}
'@
$inputStream=[GrantStream]::Open()
function readFrameBytes([byte[]]$bytes,[int]$count) {
 $at=0
 while($at -lt $count){
  $left=10000-[int]$clock.ElapsedMilliseconds
  if($left -le 0){throw 'Input deadline'}
  $read=$inputStream.ReadAsync($bytes,$at,($count-$at))
  if(!$read.Wait($left) -or !$read.Result){throw 'Incomplete frame'}
  $at+=$read.Result
 }
}
$header=[byte[]]::new(4)
$part=[byte[]]::new(4096)
$body=[IO.MemoryStream]::new()
while($true){
 readFrameBytes $header 4
 $n=[BitConverter]::ToUInt32($header,0)
 if($n -eq 0){break}
 if($n -eq [uint32]::MaxValue){continue}
 if($n -gt (4096-$body.Length)){throw 'Invalid input'}
 readFrameBytes $part $n
 $body.Write($part,0,$n)
}
if(!$body.Length){throw 'Missing input'}
$who=[Security.Principal.WindowsIdentity]::GetCurrent().User
$session=[GrantStream]::WTSGetActiveConsoleSessionId()
if(!$session -or $session -gt [int]::MaxValue){throw 'Missing interactive console'}
$acl=[IO.Pipes.PipeSecurity]::new()
$acl.SetAccessRuleProtection($true,$false)
$network=[Security.Principal.SecurityIdentifier]::new('S-1-5-2')
$acl.AddAccessRule([IO.Pipes.PipeAccessRule]::new($network,'FullControl','Deny'))
$acl.AddAccessRule([IO.Pipes.PipeAccessRule]::new($who,'ReadWrite','Allow'))
$name='Zerus-FirstGrant-'+[guid]::NewGuid().ToString()
$wait=@()
foreach($i in 0..2){
 $direction=if($i){'In'}else{'Out'}
 $pipe=if($PSVersionTable.PSEdition -eq 'Core'){
  [IO.Pipes.NamedPipeServerStreamAcl]::Create("$name-$i",$direction,1,'Byte','Asynchronous',16384,16384,$acl)
 }else{
  [IO.Pipes.NamedPipeServerStream]::new("$name-$i",$direction,1,'Byte','Asynchronous',16384,16384,$acl)
 }
 $pipes+=$pipe
 $wait+=$pipe.WaitForConnectionAsync()
}
$s=New-Object -ComObject 'Schedule.Service'
$s.Connect()
$f=$s.GetFolder('\')
$d=$s.NewTask(0)
$d.Principal.UserId=$who.Value
$d.Principal.LogonType=3
$d.Principal.RunLevel=0
$d.Settings.DisallowStartIfOnBatteries=$false
$d.Settings.StopIfGoingOnBatteries=$false
$d.Settings.ExecutionTimeLimit='PT40S'
$a=$d.Actions.Create(0)
$a.Path=[IO.Path]::Combine([Environment]::SystemDirectory,'cmd.exe')
$a.WorkingDirectory=[IO.Path]::Combine([Environment]::GetFolderPath('UserProfile'),'.local\bin')
if(!(Test-Path -LiteralPath ([IO.Path]::Combine($a.WorkingDirectory,'hgs.exe')) -PathType Leaf)){throw 'Missing CLI'}
# Only canonical UUIDs and a fixed verb enter this command. The envelope,
# signature and reply stay off the command line and disk.
$a.Arguments="/d /q /v:off /c .\hgs.exe --expect-machine __MACHINE__ desktop windows-setup __VERB__ grant-background --json <\\.\pipe\$name-0 >\\.\pipe\$name-1 2>\\.\pipe\$name-2"
$task=$f.RegisterTaskDefinition($name,$d,2,$who.Value,$null,3,$null)
# TASK_RUN_USE_SESSION_ID and TASK_RUN_USER_SID
$run=$task.RunEx($null,12,[int]$session,$who.Value)
foreach($t in $wait){waitFor $t}
# Withdraw the temporary registration before the client gets any bytes.
# No scheduled task ever receives a grant or controls the service itself.
$f.DeleteTask($name,0)
$task=$null
if([GrantStream]::WTSGetActiveConsoleSessionId() -ne $session -or $clock.ElapsedMilliseconds -gt 12000){throw 'Console unavailable'}
$reply=$pipes[1].CopyToAsync([Console]::OpenStandardOutput())
$errors=[byte[]]::new(4096)
$failure=$pipes[2].ReadAsync($errors,0,$errors.Length)
waitFor ($pipes[0].WriteAsync($body.ToArray(),0,[int]$body.Length))
$pipes[0].Dispose()
waitFor $failure
if($failure.Result){
 [Console]::OpenStandardError().Write($errors,0,$failure.Result)
}else{
 waitFor $reply
 $exit=0
}
}catch{
 [Console]::Error.WriteLine('hgs: Windows first-grant client unavailable')
}finally{
 foreach($pipe in $pipes){$pipe.Dispose()}
 if($task){$f.DeleteTask($name,0)}
}
exit $exit

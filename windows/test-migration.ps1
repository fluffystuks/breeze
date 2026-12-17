# Exercise the embedded migration without touching the registry or Task Scheduler.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/tray-startup.ps1"
function Get-TrayIdentity { @{ Name = "user"; User = @{ Value = "S-test" } } }
$migrate = [scriptblock]::Create((Get-Content -Raw -LiteralPath "$PSScriptRoot/migrate.ps1"))
$env:MIHOMO_CONFIG_DIR = "C:\O'Brien & Co"
$env:MIHOMO_LAUNCHER = "$env:MIHOMO_CONFIG_DIR\vpn-launcher.exe"
$env:MIHOMO_CLIENT = "$env:MIHOMO_CONFIG_DIR\bin\vpn.exe"
$env:MIHOMO_CORE = "$env:MIHOMO_CONFIG_DIR\mihomo.exe"
$state = @{ Tasks = @{}; Tray = $null; Writes = 0 }
function Test-Path { param($LiteralPath) return $true }
function Get-ItemProperty { param($LiteralPath) @{ 'mihomo-lite-tray' = $state.Tray } }
function Remove-ItemProperty { param($LiteralPath, $Name) $state.Tray = $null }
function Get-ScheduledTask {
    param($TaskPath, $TaskName)
    if ($TaskName) { return $state.Tasks[$TaskName] }
    $state.Tasks.Values
}
function New-ScheduledTaskTrigger { param([switch]$AtLogOn, $User) @{ User = $User; Logon = $AtLogOn } }
function New-ScheduledTaskPrincipal { param($UserId, $LogonType, $RunLevel) @{ RunLevel = $RunLevel; UserId = $UserId } }
function New-ScheduledTaskSettingsSet { param([switch]$AllowStartIfOnBatteries, [switch]$DontStopIfGoingOnBatteries) @{} }
function Register-ScheduledTask {
    param($TaskPath, $TaskName, $Action, $Trigger, $Settings, $Principal, [switch]$Force)
    if ($state.Fail) { throw 'Registration failed' }
    if (!$Trigger.Logon -or $Trigger.User -ne $Principal.UserId -or $Principal.RunLevel -ne 'Limited') { throw 'Wrong tray principal' }
    $state.Tasks[$TaskName] = @{ TaskName = $TaskName; Actions = @($Action); Principal = $Principal }
    $state.Writes++
}
function Unregister-ScheduledTask { param($TaskPath, $TaskName, $Confirm) $state.Tasks.Remove($TaskName) }
function New-ScheduledTaskAction {
    param($Execute, $Argument, $WorkingDirectory)
    @{ Execute = $Execute; Arguments = $Argument; WorkingDirectory = $WorkingDirectory }
}
function Set-ScheduledTask {
    param($TaskPath, $TaskName, $Action, $Trigger)
    if ($Trigger) { $state.Tasks[$TaskName].Triggers = @($Trigger) }
    $state.Tasks[$TaskName].Actions = @($Action)
    $state.Writes++
}
function Start-Process {
    param($FilePath, $ArgumentList, $Verb, $WindowStyle, [switch]$Wait, [switch]$PassThru)
    $bytes = [Convert]::FromBase64String(($ArgumentList -split ' ')[-1])
    & ([scriptblock]::Create([Text.Encoding]::Unicode.GetString($bytes)))
    @{ ExitCode = 0 }
}
& $migrate
if ($state.Writes) { throw 'Created an unconfigured startup entry' }
$state.Tray = '"vpn.exe" tray run'
foreach ($name in 'mihomo-lite-autostart','mihomo-lite-autoupdate') {
    $state.Tasks[$name] = @{ TaskName = $name; Actions = @(@{ Execute = 'old.exe' }) }
}
& $migrate
$core = $state.Tasks['mihomo-lite-autostart'].Actions[0]
$update = $state.Tasks['mihomo-lite-autoupdate'].Actions[0]
if ($core.Execute -ne $env:MIHOMO_LAUNCHER -or $core.Arguments -ne ('core "{0}"' -f $env:MIHOMO_CORE) -or
    $core.WorkingDirectory -ne $env:MIHOMO_CONFIG_DIR) { throw 'Wrong VPN startup action' }
if ($update.Execute -ne $env:MIHOMO_LAUNCHER -or $update.Arguments -ne ('update "{0}"' -f $env:MIHOMO_CLIENT)) {
    throw 'Wrong subscription update action'
}
$trayTask = $state.Tasks.Values | Where-Object { $_.TaskName -like 'mihomo-lite-tray-*' }
if ($state.Tray -or $trayTask.Actions[0].Execute -ne $env:MIHOMO_LAUNCHER -or
    $trayTask.Actions[0].Arguments -ne ('tray "{0}"' -f $env:MIHOMO_CLIENT)) { throw 'Wrong tray command' }
& $migrate
if ($state.Writes -ne 3) { throw 'Repeated migration changed existing entries' }

# The selected core and its profile must survive a launcher repair.
$env:MIHOMO_CORE = "$env:MIHOMO_CONFIG_DIR\meowz.exe"
$env:MIHOMO_CONFIG_DIR = "$env:MIHOMO_CONFIG_DIR\meowz"
& $migrate
$action = $state.Tasks['mihomo-lite-autostart'].Actions[0]
if ($action.Arguments -ne ('core "{0}"' -f $env:MIHOMO_CORE) -or
    $action.WorkingDirectory -ne $env:MIHOMO_CONFIG_DIR) { throw 'Wrong MeowZ profile' }
& $migrate
if ($state.Writes -ne 4) { throw 'MeowZ migration was not idempotent' }

$vpn = $state.Tasks['mihomo-lite-autostart']
$vpn.Triggers = @(@{ CimClass = @{ CimClassName = 'MSFT_TaskLogonTrigger' }; Delay = 'PT5S' })
& $migrate
if ($vpn.Triggers[0].Delay -ne 'PT0S') { throw 'Default delay retained' }
$vpn.Triggers[0].Delay = 'PT20S'
& $migrate
if ($state.Writes -ne 5 -or $vpn.Triggers[0].Delay -ne 'PT20S') { throw 'Custom delay changed' }
Set-TrayStartup off
& $migrate
if ((Set-TrayStartup status) -ne 'off') { throw 'Reactivated disabled tray' }
$state.Tray = 'legacy'
$state.Fail = $true
try { & $migrate } catch { if ($_.Exception.Message -ne 'Registration failed') { throw } }
if ($state.Tray -ne 'legacy') { throw 'Lost fallback on failure' }

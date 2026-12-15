# Exercise the embedded migration without touching the registry or Task Scheduler.
$ErrorActionPreference = 'Stop'
$migrate = [scriptblock]::Create((Get-Content -Raw -LiteralPath "$PSScriptRoot/migrate.ps1"))
$env:MIHOMO_CONFIG_DIR = "C:\O'Brien & Co"
$env:MIHOMO_LAUNCHER = "$env:MIHOMO_CONFIG_DIR\vpn-launcher.exe"
$env:MIHOMO_CLIENT = "$env:MIHOMO_CONFIG_DIR\bin\vpn.exe"
$env:MIHOMO_CORE = "$env:MIHOMO_CONFIG_DIR\mihomo.exe"
$state = @{ Tasks = @{}; Tray = $null; Writes = 0 }
function Test-Path { param($LiteralPath) return $true }
function Get-ItemProperty { param($LiteralPath) @{ 'mihomo-lite-tray' = $state.Tray } }
function Set-ItemProperty { param($LiteralPath, $Name, $Value) $state.Tray = $Value; $state.Writes++ }
function Get-ScheduledTask { param($TaskPath) $state.Tasks.Values }
function New-ScheduledTaskAction {
    param($Execute, $Argument, $WorkingDirectory)
    @{ Execute = $Execute; Arguments = $Argument; WorkingDirectory = $WorkingDirectory }
}
function Set-ScheduledTask {
    param($TaskPath, $TaskName, $Action)
    if ($args.Count) { throw 'Only the action should change' }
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
if ($state.Tray -ne ('"{0}" tray "{1}"' -f $env:MIHOMO_LAUNCHER, $env:MIHOMO_CLIENT)) { throw 'Wrong tray command' }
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

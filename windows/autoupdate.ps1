$ErrorActionPreference = 'Stop'
$interval = [TimeSpan]::FromHours([int]$env:MIHOMO_UPDATE_HOURS)
$trigger = New-ScheduledTaskTrigger -Once -At ((Get-Date) + $interval) -RepetitionInterval $interval
$action = New-ScheduledTaskAction -Execute $env:MIHOMO_LAUNCHER -Argument ('update "{0}"' -f $env:MIHOMO_CLIENT)
Register-ScheduledTask -TaskName 'mihomo-lite-autoupdate' -Action $action -Trigger $trigger -Force | Out-Null

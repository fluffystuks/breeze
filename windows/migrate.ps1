# Embedded in vpn.exe. Migrate enabled startup entries and retain custom VPN delays.
$ErrorActionPreference = 'Stop'
$launcher = $env:MIHOMO_LAUNCHER
$client = $env:MIHOMO_CLIENT
Set-TrayStartup 'migrate' $launcher $client

$tasks = Get-ScheduledTask -TaskPath '\' | Where-Object { $_.TaskName -in 'mihomo-lite-autoupdate','mihomo-lite-autostart' }
foreach ($task in $tasks) {
    if ($task.Actions.Count -ne 1) { throw "Unexpected actions for $($task.TaskName)" }
    $old = $task.Actions[0]
    if ($task.TaskName -eq 'mihomo-lite-autoupdate') {
        $arguments = 'update "{0}"' -f $client
        if ($old.Execute -ne $launcher -or $old.Arguments -ne $arguments) {
            $action = New-ScheduledTaskAction -Execute $launcher -Argument $arguments
            Set-ScheduledTask -TaskPath '\' -TaskName 'mihomo-lite-autoupdate' -Action $action | Out-Null
        }
        continue
    }

    $dir = $env:MIHOMO_CONFIG_DIR
    $core = $env:MIHOMO_CORE
    $defaultDelay = $task.Triggers.Count -eq 1 -and $task.Triggers[0].CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger' -and $task.Triggers[0].Delay -eq 'PT5S'
    if (!$defaultDelay -and $old.Execute -eq $launcher -and $old.Arguments -eq ('core "{0}"' -f $core) -and $old.WorkingDirectory -eq $dir) {
        continue
    }
    # Only the existing highest-privilege task may need elevation.
    $change = {
        param($launcher, $core, $dir)
        $ErrorActionPreference = 'Stop'
        $action = New-ScheduledTaskAction -Execute $launcher -Argument ('core "{0}"' -f $core) -WorkingDirectory $dir
        $task = Get-ScheduledTask -TaskPath '\' -TaskName 'mihomo-lite-autostart'
        $params = @{ Action = $action }
        if ($task.Triggers.Count -eq 1 -and $task.Triggers[0].CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger' -and $task.Triggers[0].Delay -eq 'PT5S') {
            $trigger = $task.Triggers[0]
            $trigger.Delay = 'PT0S'
            $params.Trigger = $trigger
        }
        Set-ScheduledTask -TaskPath '\' -TaskName 'mihomo-lite-autostart' @params | Out-Null
    }
    $values = @($launcher, $core, $dir) | ForEach-Object { "'" + $_.Replace("'", "''") + "'" }
    $script = '& {' + $change.ToString() + '} ' + ($values -join ' ')
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script))
    $p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList "-NoProfile -EncodedCommand $encoded"
    if ($p.ExitCode -ne 0) { throw 'Failed to migrate VPN startup task' }
}

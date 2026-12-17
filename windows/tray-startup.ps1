function Get-TrayIdentity { [Security.Principal.WindowsIdentity]::GetCurrent() }
function Set-TrayStartup($mode, $launcher, $client) {
    $ErrorActionPreference = 'Stop'
    $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    $legacy = 'mihomo-lite-tray'
    $identity = Get-TrayIdentity
    $name = "$legacy-$($identity.User.Value)"
    $old = if (Test-Path -LiteralPath $run) { (Get-ItemProperty -LiteralPath $run).$legacy }
    $task = Get-ScheduledTask -TaskPath '\' | Where-Object { $_.TaskName -eq $name }
    if ($mode -eq 'status') {
        if ($old -or ($task -and $task.State -ne 'Disabled')) { 'on' } else { 'off' }
        return
    }
    if ($mode -eq 'off') {
        if ($task) { Unregister-ScheduledTask -TaskPath '\' -TaskName $name -Confirm:$false }
    } else {
        $argument = 'tray "{0}"' -f $client
        if ($mode -eq 'migrate' -and !$old -and !$task) { return }
        if (!$task) {
            $action = New-ScheduledTaskAction -Execute $launcher -Argument $argument
            $trigger = New-ScheduledTaskTrigger -AtLogOn -User $identity.Name
            $principal = New-ScheduledTaskPrincipal -UserId $identity.Name -LogonType Interactive -RunLevel Limited
            $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
            Register-ScheduledTask -TaskPath '\' -TaskName $name -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
        } else {
            if ($task.Actions.Count -ne 1 -or $task.Principal.RunLevel -ne 'Limited') { throw 'Unexpected tray task' }
            if ($task.Actions[0].Execute -ne $launcher -or $task.Actions[0].Arguments -ne $argument) {
                $action = New-ScheduledTaskAction -Execute $launcher -Argument $argument
                Set-ScheduledTask -TaskPath '\' -TaskName $name -Action $action | Out-Null
            }
            if ($mode -eq 'on' -and $task.State -eq 'Disabled') {
                Enable-ScheduledTask -TaskPath '\' -TaskName $name | Out-Null
            }
        }
    }
    if ($old) { Remove-ItemProperty -LiteralPath $run -Name $legacy }
}

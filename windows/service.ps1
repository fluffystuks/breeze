# Embedded in the Windows client. Only install/remove require administrator consent.
$ErrorActionPreference = 'Stop'
$name = 'mihomo-lite'
$root = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) $name
$homeDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'mihomo'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$sid = $identity.User.Value
if ($sid -ne $owner -or $homeDir -ne $profileDir) { throw 'Use the same administrator account and default profile' }
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (!$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Administrator required' }
$sc = Join-Path $env:SystemRoot 'System32\sc.exe'
$svc = Get-Service -Name $name -ErrorAction SilentlyContinue
if ($svc -and $svc.Status -ne 'Stopped') { throw 'Stop the VPN first' }
if (Get-Process mihomo,meowz -ErrorAction SilentlyContinue) { throw 'Stop the VPN first' }
$marker = Join-Path $root 'owner.txt'
if ($remove) {
    if (!(Test-Path -LiteralPath $marker) -or [IO.File]::ReadAllText($marker) -ne $sid) { throw 'Unknown service owner' }
    if ($svc) {
        & $sc delete $name
        if ($LASTEXITCODE) { throw 'Cannot remove service' }
    }
    Remove-Item -LiteralPath $root -Recurse -Force
    return
}
if ($svc -or (Test-Path -LiteralPath $root)) { throw 'Remove the previous service first' }
$created = $false
New-Item -ItemType Directory -Path $root -ErrorAction Stop | Out-Null
try {
    foreach ($entry in $files.GetEnumerator()) {
        $dst = Join-Path $root $entry.Key
        [IO.File]::Copy((Join-Path $homeDir $entry.Key), $dst)
        if ((Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash -ne $entry.Value) { throw 'File changed during installation' }
    }
    $bin = '"{0}" service "{1}"' -f (Join-Path $root 'vpn-launcher.exe'), $homeDir
    New-Service -Name $name -BinaryPathName $bin -StartupType Manual -DisplayName 'mihomo-lite VPN' | Out-Null
    $created = $true
    # Owner can query/start/stop, never change the executable or service ACL.
    $acl = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;CCLCSWRPWPLO;;;$sid)"
    & $sc sdset $name $acl
    if ($LASTEXITCODE) { throw 'Cannot set service permissions' }
    [IO.File]::WriteAllText($marker,$sid)
    [IO.File]::WriteAllText((Join-Path $root 'profile.txt'),$homeDir)
    $legacy = Get-ScheduledTask -TaskPath '\' | Where-Object TaskName -eq 'mihomo-lite-autostart'
    if ($legacy) {
        if ($legacy.Actions.Count -ne 1 -or $legacy.Actions[0].Execute -ne (Join-Path $homeDir 'vpn-launcher.exe')) { throw 'Unknown startup task' }
        Unregister-ScheduledTask -InputObject $legacy -Confirm:$false
    }
} catch {
    if ($created) { & $sc delete $name }
    Remove-Item -LiteralPath $root -Recurse -Force
    throw
}

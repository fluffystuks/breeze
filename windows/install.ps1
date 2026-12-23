param([switch]$Develop, [switch]$Desktop, [switch]$WindowsPreview, [switch]$InstallService)

& {
$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$ProgressPreference = 'SilentlyContinue'
$MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
$BinDir = Join-Path $MihomoDir "bin"
$vpnExe = Join-Path $BinDir "vpn.exe"
$coreExe = Join-Path $MihomoDir "mihomo.exe"
$setupService = $InstallService -and !(Get-Service -Name mihomo-lite -ErrorAction SilentlyContinue)
if ($setupService) {
    if (Get-Process -Name mihomo,meowz -ErrorAction SilentlyContinue) {
        throw 'Для установки службы сначала выключите VPN и повторите установку.'
    }
    if ($env:MIHOMO_DIR -and $env:MIHOMO_DIR -ne $MihomoDir) {
        throw 'Служба поддерживает только стандартный профиль Windows.'
    }
}
# An x64 setup process under ARM64 emulation can report AMD64 in both
# environment variables. Ask Windows which machine runs the native system.
if (-not ('MihomoLite.NativeMachine' -as [type])) {
    Add-Type -Namespace MihomoLite -Name NativeMachine -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError=true)]
public static extern bool IsWow64Process2(System.IntPtr process, out ushort guest, out ushort nativeMachine);
'@
}
$cpu = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
[uint16]$guest = 0
[uint16]$machine = 0
try {
    if ([MihomoLite.NativeMachine]::IsWow64Process2([IntPtr](-1), [ref]$guest, [ref]$machine)) {
        if ($machine -eq 0xAA64) { $cpu = 'ARM64' }
        elseif ($machine -eq 0x8664) { $cpu = 'AMD64' }
    }
} catch [System.EntryPointNotFoundException] {
    # Older Windows versions only expose the environment variables.
}
switch ($cpu) {
    "ARM64" {
        $arch = $coreArch = "arm64"
        $coreHash = "1c97ca17a867bad9a5052cb3a3e2773c7ae6da814acb662c6047549ed7c243d2"
    }
    "AMD64" {
        $arch = "amd64"
        $coreArch = "amd64-compatible"
        $coreHash = "ef7dd4dfd66a3c0f89325b6a69a946ca0962f5419c2e35df70d64647cde5dc6a"
    }
    default { throw "Unsupported architecture: $cpu" }
}

function Get-InstallerHash($path) {
    try {
        $digest = (Get-FileHash -LiteralPath $path -Algorithm SHA256 -ErrorAction Stop).Hash
        if (!$digest) { throw 'Файл недоступен.' }
        return $digest
    } catch {
        throw "Не удалось прочитать $path для проверки SHA-256. Проверьте журнал защиты Windows. $($_.Exception.Message)"
    }
}

function Get-VerifiedFile($url, $path, $hash) {
    Write-Host "Скачиваю $([IO.Path]::GetFileName($url))..."
    Invoke-WebRequest -UseBasicParsing -TimeoutSec 120 -Uri $url -OutFile $path
    if ((Get-InstallerHash $path) -ne $hash) {
        throw "SHA-256 mismatch: $url"
    }
}

$base = "https://github.com/fluffystuks/breeze/releases/latest/download"
if ($WindowsPreview) {
    $base = "https://github.com/fluffystuks/breeze/releases/download/develop-windows"
} elseif ($Develop) {
    $base = "https://github.com/fluffystuks/breeze/releases/download/develop"
}
$asset = "mihomo-lite-windows-$arch.exe"
$tmp = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "Загружаю контрольные суммы для Windows $arch..."
    Invoke-WebRequest -UseBasicParsing -TimeoutSec 30 -Uri "$base/SHA256SUMS.txt" -OutFile "$tmp\sums.txt"
    $sums = Get-Content -Raw -LiteralPath "$tmp\sums.txt"
    if ($sums -notmatch "(?m)^([a-f0-9]{64}) +$([regex]::Escape($asset))\r?$") {
        throw "Missing SHA-256 for $asset"
    }
    $clientHash = $Matches[1]
    Get-VerifiedFile "$base/$asset" "$tmp\vpn.exe" $clientHash
    New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
    if (!(Test-Path -LiteralPath $coreExe) -and !(Get-Command mihomo.exe -ErrorAction SilentlyContinue)) {
        $url = "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.35/mihomo-windows-$coreArch-v1.19.35.zip"
        Get-VerifiedFile $url "$tmp\core.zip" $coreHash
        Expand-Archive -LiteralPath "$tmp\core.zip" -DestinationPath "$tmp\core"
        $core = Get-ChildItem "$tmp\core" -Recurse -Filter 'mihomo*.exe' | Select-Object -First 1
        if (!$core) { throw "Missing mihomo.exe in archive" }
        Copy-Item -LiteralPath $core.FullName -Destination $coreExe
    }
    Write-Host "Устанавливаю vpn.exe и настраиваю запуск..."
    if (-not ('MihomoLite.ClientFiles' -as [type])) {
        Add-Type -Namespace MihomoLite -Name ClientFiles -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet=System.Runtime.InteropServices.CharSet.Unicode, SetLastError=true)]
public static extern bool MoveFileEx(string source, string destination, uint flags);
'@
    }
    $stage = Join-Path $BinDir ([guid]::NewGuid().ToString() + '.exe')
    $lock = [IO.File]::Open((Join-Path $MihomoDir 'client-upgrade.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    $restart = $false
    try {
        Copy-Item -LiteralPath "$tmp\vpn.exe" -Destination $stage
        if ((Get-InstallerHash $stage) -ne $clientHash) {
            throw 'Staged vpn.exe checksum mismatch'
        }
        $candidateVersion = & $stage version
        if ($LASTEXITCODE -ne 0 -or $candidateVersion -notmatch '^mihomo-lite v[0-9]+\.[0-9]+\.[0-9]+$') {
            throw 'Cannot start the downloaded vpn.exe. Existing installation unchanged.'
        }
        $tray = Get-CimInstance Win32_Process -Filter "Name='vpn.exe'" | Where-Object {
            $_.ExecutablePath -eq $vpnExe -and $_.CommandLine -like '*tray run*'
        }
        foreach ($process in $tray) {
            Stop-Process -Id $process.ProcessId -Force
            $restart = $true
            Wait-Process -Id $process.ProcessId -Timeout 5 -ErrorAction SilentlyContinue
        }
        # MOVEFILE_REPLACE_EXISTING on the same volume, without a copy fallback.
        if (![MihomoLite.ClientFiles]::MoveFileEx($stage, $vpnExe, 1)) {
            throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error())
        }
        $previousSync = $env:MIHOMO_SYNC_LAUNCHER
        try {
            $env:MIHOMO_SYNC_LAUNCHER = '1'
            & $vpnExe
            if ($LASTEXITCODE -ne 0) { Write-Warning 'Launcher setup failed. Retry with vpn status.' }
        } finally {
            $env:MIHOMO_SYNC_LAUNCHER = $previousSync
        }
    } finally {
        $lock.Dispose()
        Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue
        if ($restart) {
            try {
                & $vpnExe tray on
                if ($LASTEXITCODE -ne 0) { Write-Warning 'Failed to restart tray. Run vpn tray on.' }
            } catch { Write-Warning $_.Exception.Message }
        }
    }
    $needMeowZ = $setupService -and (!(Test-Path -LiteralPath "$MihomoDir\meowz.exe") -or
                                     !(Test-Path -LiteralPath "$MihomoDir\wintun.dll"))
    if ($needMeowZ -or $env:MIHOMO_INSTALL_MEOWZ -eq '1') {
        & $vpnExe upgrade meowz
        if ($LASTEXITCODE -ne 0) { throw 'MeowZ installation failed' }
    }
    if ($setupService) {
        & $vpnExe service install
        if ($LASTEXITCODE -ne 0) { throw 'Не удалось установить службу VPN. Проверьте права администратора и подтвердите запрос UAC.' }
    }
    if ($InstallService) {
        & $vpnExe service status
        if ($LASTEXITCODE -ne 0 -or !(Get-Service -Name mihomo-lite -ErrorAction SilentlyContinue)) {
            throw 'Не удалось подтвердить установку службы VPN.'
        }
    }
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force
}

$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (($userPath -split ";") -notcontains $BinDir) {
    [Environment]::SetEnvironmentVariable("Path", "$BinDir;$userPath", "User")
}
if (($env:Path -split ";") -notcontains $BinDir) { $env:Path = "$BinDir;$env:Path" }
# The old installer dot-sourced windows\vpn.ps1, shadowing vpn.exe.
$legacy = Get-Command vpn -CommandType Function -ErrorAction SilentlyContinue
$legacyFile = if ($legacy -and $legacy.Definition -match 'Import-VpnModules') { $legacy.ScriptBlock.File }
$encoding = [Text.UTF8Encoding]::new($true)
$OldCompLine = 'Invoke-Expression (& vpn completions powershell | Out-String)'
$CompLine = "if (Get-Command vpn.exe -ErrorAction SilentlyContinue) { $OldCompLine }"
if ($PROFILE -and (Test-Path -LiteralPath $PROFILE)) {
    $reader = [IO.StreamReader]::new($PROFILE, [Text.Encoding]::Default, $true)
    try {
        $content = $reader.ReadToEnd()
        $encoding = $reader.CurrentEncoding
    } finally { $reader.Dispose() }
    $pattern = '(?im)^[ \t]*\.[ \t]+"([^"\r\n]+[\\/]windows[\\/]vpn\.ps1)"[ \t]*(?:\r?\n|$)'
    $updated = [regex]::Replace($content, $pattern, {
        param($line)
        $file = $line.Groups[1].Value
        if ($file -eq $legacyFile -or $file -match '[\\/]mihomo-lite[\\/]windows[\\/]vpn\.ps1$') { return '' }
        return $line.Value
    })
    $updated = [regex]::Replace($updated, '(?m)^' + [regex]::Escape($OldCompLine) + '(?=\r?$)', $CompLine)
    if ($updated -cne $content) {
        [IO.File]::WriteAllText($PROFILE, $updated, $encoding)
    }
}
if ($legacyFile -match '[\\/]windows[\\/]vpn\.ps1$') {
    Remove-Item Function:\vpn
}
if ($PROFILE -and (!(Test-Path $PROFILE) -or !(Select-String -Path $PROFILE -Pattern "vpn completions powershell" -Quiet))) {
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $PROFILE) | Out-Null
    [System.IO.File]::AppendAllText($PROFILE, "`r`n$CompLine`r`n", $encoding)
}
if ($Desktop) {
    $launcher = Join-Path $MihomoDir 'vpn-launcher.exe'
    if (!(Test-Path -LiteralPath $launcher)) { throw 'Не удалось установить лаунчер Breeze.' }
    $link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Breeze.lnk'
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
    $shortcut.TargetPath = $launcher
    $shortcut.Arguments = 'tray "' + $vpnExe + '"'
    $shortcut.WorkingDirectory = $MihomoDir
    $shortcut.Save()
    $legacyLink = Join-Path ([Environment]::GetFolderPath('Programs')) 'mihomo-lite.lnk'
    if ((Test-Path -LiteralPath $legacyLink) -and ((New-Object -ComObject WScript.Shell).CreateShortcut($legacyLink).TargetPath -eq $launcher)) {
        Remove-Item -LiteralPath $legacyLink
    }
    if (!$restart -or $LASTEXITCODE -ne 0) { & $vpnExe tray on }
    if ($LASTEXITCODE -ne 0) { throw 'Не удалось запустить трей. Откройте Breeze через меню «Пуск».' }
    return
}
Write-Host "Installed $vpnExe. Запустите vpn tray on. При первом запуске настройте подписку в окне приложения."
}

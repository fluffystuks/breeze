$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
$BinDir = Join-Path $MihomoDir "bin"
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null

$arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "amd64" }
$vpnAsset = "mihomo-lite-windows-$arch.exe"
$vpnExe = Join-Path $BinDir "vpn.exe"
$dlUrl = "https://github.com/fluffystuks/mihomo-lite/releases/latest/download/$vpnAsset"
$tmpVpn = Join-Path $env:TEMP $vpnAsset

$downloaded = $false
try {
    & curl.exe -fsSL $dlUrl -o $tmpVpn
    if ($LASTEXITCODE -eq 0 -and (Test-Path $tmpVpn)) {
        Move-Item -Path $tmpVpn -Destination $vpnExe -Force
        $downloaded = $true
    }
} catch {}

if (-not $downloaded) {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargo -and (Test-Path (Join-Path $RepoDir "Cargo.toml"))) {
        Write-Host "Релиз на GitHub не найден, собираю vpn.exe локально через cargo..."
        Push-Location $RepoDir
        try {
            & cargo build --release
            if ($LASTEXITCODE -ne 0) { throw "Ошибка cargo build --release" }
            Copy-Item -Path (Join-Path $RepoDir "target\release\vpn.exe") -Destination $vpnExe -Force
        } finally {
            Pop-Location
        }
    } else {
        Write-Host "Ошибка: не удалось скачать $dlUrl и не найден cargo для локальной сборки." -ForegroundColor Red
        exit 1
    }
}
Write-Host "Установлен: $vpnExe" -ForegroundColor Green

# Add %LOCALAPPDATA%\mihomo\bin to user PATH if missing
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not $userPath) { $userPath = "" }
$parts = @($userPath -split ";" | Where-Object { $_ })
if ($parts -notcontains $BinDir) {
    $newPath = ($parts + $BinDir) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
    $env:Path = "$BinDir;$env:Path"
    Write-Host "Добавлен в PATH: $BinDir"
}

$ProfileDir = Split-Path -Parent $PROFILE
New-Item -ItemType Directory -Force -Path $ProfileDir | Out-Null
$CompLine = 'Invoke-Expression (& vpn completions powershell | Out-String)'
if (-not (Test-Path $PROFILE) -or -not (Select-String -Path $PROFILE -Pattern "vpn completions powershell" -Quiet)) {
    [System.IO.File]::AppendAllText($PROFILE, "`r`n$CompLine`r`n", [System.Text.UTF8Encoding]::new($true))
    Write-Host "Добавлено автодополнение в $PROFILE"
}

$MihomoExe = Join-Path $MihomoDir "mihomo.exe"
$MihomoCmd = Get-Command mihomo -ErrorAction SilentlyContinue
if (-not $MihomoCmd -and -not (Test-Path $MihomoExe)) {
    & $vpnExe upgrade core
}

Write-Host "Готово! Перезапустите PowerShell и выполните:"
Write-Host "  vpn add <ссылка_на_подписку>"
Write-Host "  vpn on"

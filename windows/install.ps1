$ErrorActionPreference = "Stop"

$RepoDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null

Copy-Item (Join-Path $RepoDir "update.py") (Join-Path $MihomoDir "update.py") -Force

$MihomoExe = Join-Path $MihomoDir "mihomo.exe"
$MihomoCmd = Get-Command mihomo -ErrorAction SilentlyContinue
if (-not $MihomoCmd -and -not (Test-Path $MihomoExe)) {
    Write-Host "Скачиваю последнюю версию mihomo.exe с GitHub Releases..."
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "amd64-compatible" }
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/MetaCubeX/mihomo/releases/latest" -Headers @{ "User-Agent" = "mihomo-lite" }
    $asset = $release.assets | Where-Object { $_.name -match "^mihomo-windows-$arch-v[0-9.]+\.zip$" } | Select-Object -First 1
    if (-not $asset) {
        Write-Host "Не удалось найти подходящий релиз. Скачайте mihomo-windows-amd64-compatible-v*.zip вручную: https://github.com/MetaCubeX/mihomo/releases" -ForegroundColor Yellow
        exit 1
    }

    $tmpZip = Join-Path $env:TEMP $asset.name
    $tmpDir = Join-Path $env:TEMP "mihomo_extract"
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $tmpZip
    if (Test-Path $tmpDir) { Remove-Item $tmpDir -Recurse -Force }
    Expand-Archive -Path $tmpZip -DestinationPath $tmpDir -Force
    $exeFile = Get-ChildItem -Path $tmpDir -Filter "*.exe" | Select-Object -First 1
    Move-Item -Path $exeFile.FullName -Destination $MihomoExe -Force
    Remove-Item $tmpZip, $tmpDir -Recurse -Force
    Write-Host "Установлен: $MihomoExe" -ForegroundColor Green
}

$ProfileDir = Split-Path -Parent $PROFILE
New-Item -ItemType Directory -Force -Path $ProfileDir | Out-Null
$SourceLine = ". `"$RepoDir\windows\vpn.ps1`""
if (-not (Test-Path $PROFILE) -or -not (Select-String -Path $PROFILE -Pattern "windows\\vpn.ps1" -Quiet)) {
    Add-Content -Path $PROFILE -Value "`n$SourceLine"
    Write-Host "Подключён windows\vpn.ps1 в $PROFILE"
}

Write-Host "Готово! Выполните:"
Write-Host "  . `$PROFILE"
Write-Host "  vpn add <ссылка_на_подписку>"
Write-Host "  vpn on"

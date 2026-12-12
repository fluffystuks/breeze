$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null

$ProfileDir = Split-Path -Parent $PROFILE
New-Item -ItemType Directory -Force -Path $ProfileDir | Out-Null
$SourceLine = ". `"$RepoDir\windows\vpn.ps1`""
if (-not (Test-Path $PROFILE) -or -not (Select-String -Path $PROFILE -Pattern "windows\\vpn\.ps1" -Quiet)) {
    [System.IO.File]::AppendAllText($PROFILE, "`r`n$SourceLine`r`n", [System.Text.UTF8Encoding]::new($true))
    Write-Host "Подключён windows\vpn.ps1 в $PROFILE"
}

$MihomoExe = Join-Path $MihomoDir "mihomo.exe"
$MihomoCmd = Get-Command mihomo -ErrorAction SilentlyContinue
if (-not $MihomoCmd -and -not (Test-Path $MihomoExe)) {
    Write-Host "Скачиваю последнюю версию mihomo.exe с GitHub Releases..."
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "amd64-compatible" }
    $effUrl = & curl.exe -fsSLI -o NUL -w "%{url_effective}" "https://github.com/MetaCubeX/mihomo/releases/latest"
    $tag = ($effUrl -split "/")[-1].Trim()
    if (-not $tag -or -not ($tag -match "^v[0-9.]+")) {
        Write-Host "Не удалось определить версию mihomo. Скачайте mihomo-windows-amd64-compatible-v*.zip вручную: https://github.com/MetaCubeX/mihomo/releases" -ForegroundColor Yellow
        exit 1
    }

    $zipName = "mihomo-windows-$arch-$tag.zip"
    $dlUrl = "https://github.com/MetaCubeX/mihomo/releases/download/$tag/$zipName"
    $tmpZip = Join-Path $env:TEMP $zipName
    $tmpDir = Join-Path $env:TEMP "mihomo_extract"

    & curl.exe -fsSL $dlUrl -o $tmpZip
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $tmpZip)) {
        Write-Host "Ошибка скачивания $dlUrl" -ForegroundColor Red
        exit 1
    }
    if (Test-Path $tmpDir) { Remove-Item $tmpDir -Recurse -Force }
    Expand-Archive -Path $tmpZip -DestinationPath $tmpDir -Force
    $exeFile = Get-ChildItem -Path $tmpDir -Filter "*.exe" | Select-Object -First 1
    & $exeFile.FullName -v *> $null
    if ($LASTEXITCODE -ne 0) {
        Write-Host "Ошибка: скачанный бинарник mihomo.exe повреждён" -ForegroundColor Red
        Remove-Item $tmpZip, $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
        exit 1
    }
    Move-Item -Path $exeFile.FullName -Destination $MihomoExe -Force
    Remove-Item $tmpZip, $tmpDir -Recurse -Force
    Write-Host "Установлен: $MihomoExe ($tag)" -ForegroundColor Green
}

Write-Host "Готово! Выполните:"
Write-Host "  . `$PROFILE"
Write-Host "  vpn add <ссылка_на_подписку>"
Write-Host "  vpn on"

$ErrorActionPreference = "Stop"

$RepoDir = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null

Copy-Item (Join-Path $RepoDir "update.py") (Join-Path $MihomoDir "update.py") -Force

$MihomoCmd = Get-Command mihomo -ErrorAction SilentlyContinue
if (-not $MihomoCmd -and -not (Test-Path (Join-Path $MihomoDir "mihomo.exe"))) {
    Write-Host "Установите mihomo.exe (например, через winget/scoop или с GitHub Releases: https://github.com/MetaCubeX/mihomo/releases)" -ForegroundColor Yellow
    Write-Host "Положите mihomo.exe в $MihomoDir или в PATH."
}

$ProfileDir = Split-Path -Parent $PROFILE
New-Item -ItemType Directory -Force -Path $ProfileDir | Out-Null
$SourceLine = ". `"$RepoDir\windows\vpn.ps1`""
if (-not (Test-Path $PROFILE) -or -not (Select-String -Path $PROFILE -Pattern "windows\\vpn.ps1" -Quiet)) {
    Add-Content -Path $PROFILE -Value "`n$SourceLine"
    Write-Host "Подключён windows\vpn.ps1 в $PROFILE"
}

Write-Host "Готово! Перезапустите PowerShell (или выполните: . `$PROFILE) и запустите:"
Write-Host "  vpn add <ссылка_на_подписку>"
Write-Host "  vpn on"

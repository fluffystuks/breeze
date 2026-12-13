# mihomo-lite: service lifecycle, status, doctor, autostart, autoupdate, upgrade, uninstall, help

function Show-VpnHelp {
    @"
Использование: vpn <команда>

Основные команды:
  on [--no-update]            Обновить подписку и запустить VPN (mihomo TUN)
  off                         Остановить VPN
  restart                     Перезапустить VPN (сброс памяти)
  status                      Статус, сервер, пинг, RAM/CPU (по умолчанию)
  add <URL>                   Добавить или заменить ссылку подписки
  update                      Обновить подписку и перезагрузить конфиг
  ui                          Открыть веб-панель (с автоподстановкой токена)

Управление в терминале:
  ping [группа]               Пинг всех серверов (от быстрого к медленному)
  use [номер|имя] [группа]    Переключить сервер прямо в консоли
  mode [rule|global|direct]   Показать или переключить режим (сохраняется)
  trace [N]                   Последние N соединений (домен -> правило -> маршрут)
  doctor                      Диагностика сервиса, API, TUN, sniffer и маршрутов

Пресеты и правила:
  preset [smart-ru|custom|provider]  Выбрать пресет правил
  rule list                          Показать свои маршруты (с номерами)
  rule add <куда> <домен|IP>         Добавить маршрут (direct|vpn|block|ai|yt|tg|ds|games)
  rule add "<сырое правило>"         Добавить сырое правило Clash
  rule rm <номер|текст>              Удалить маршрут по номеру или подстроке
  rule edit                          Редактировать custom-rules.txt (с автоприменением)
  rule apply                         Применить изменения из custom-rules.txt

Система:
  autostart [on|off|status]            Автозапуск VPN при входе в Windows
  autoupdate [on [часы]|off|status]    Автообновление подписки (по умолч. раз в 2 ч.)
  update-check [on|off|status]         Автопроверка обновлений клиента при запуске
  tray [on|off|status|autostart]       Иконка в системном трее (статус, пауза, серверы)
  upgrade [client|core]                Обновить клиент mihomo-lite и ядро mihomo.exe
  uninstall                            Полное удаление задач, конфигов и профиля
  help                                 Показать эту справку
"@ | Write-Host
}

function Get-VpnClientVersion {
    $repoRoot = Split-Path -Parent $script:VpnBaseDir
    $vf = Join-Path $repoRoot "VERSION"
    if (Test-Path -LiteralPath $vf) {
        return (Get-Content -LiteralPath $vf -Raw).Trim()
    }
    return "0.0.0"
}

function Test-VpnVersionGreater {
    param([string]$Remote, [string]$Local)
    if (-not $Remote -or -not $Local) { return $false }
    try {
        $rv = [version]($Remote.Trim().TrimStart("v"))
        $lv = [version]($Local.Trim().TrimStart("v"))
        return ($rv -gt $lv)
    } catch {
        return $false
    }
}

function Test-VpnUpdateCheckEnabled {
    param([string]$MihomoDir)
    return (-not (Test-Path -LiteralPath (Join-Path $MihomoDir "update-check.off")))
}

function Get-VpnRemoteClientVersion {
    param([int]$TimeoutSec = 3)
    try {
        $resp = Invoke-RestMethod -Uri "https://raw.githubusercontent.com/fluffystuks/mihomo-lite/main/VERSION" -TimeoutSec $TimeoutSec -ErrorAction Stop
        $trimmed = ("$resp").Trim()
        if ($trimmed -match '^\d+(\.\d+){0,2}$') {
            return $trimmed
        }
    } catch {}
    return ""
}

function Write-VpnUpdateState {
    param([string]$MihomoDir, [string]$Latest)
    $stateFile = Join-Path $MihomoDir "client-update.state"
    $prevNotified = ""
    if (Test-Path -LiteralPath $stateFile) {
        try {
            $lines = [System.IO.File]::ReadAllLines($stateFile, [System.Text.UTF8Encoding]::new($false))
            foreach ($line in $lines) {
                if ($line -match '^notified_version=(.*)$') {
                    $prevNotified = $matches[1].Trim()
                    break
                }
            }
        } catch {}
    }
    try {
        if (-not (Test-Path -LiteralPath $MihomoDir)) {
            New-Item -ItemType Directory -Path $MihomoDir -Force | Out-Null
        }
        $now = [int][DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
        $body = "checked_at=$now`nlatest_version=$Latest`nnotified_version=$prevNotified`n"
        [System.IO.File]::WriteAllText($stateFile, $body, [System.Text.UTF8Encoding]::new($false))
    } catch {}
}

function Show-VpnClientUpdateHint {
    param([string]$MihomoDir)
    if (-not (Test-VpnUpdateCheckEnabled -MihomoDir $MihomoDir)) { return }
    $stateFile = Join-Path $MihomoDir "client-update.state"
    if (-not (Test-Path -LiteralPath $stateFile)) { return }
    $latest = ""
    try {
        foreach ($line in [System.IO.File]::ReadAllLines($stateFile, [System.Text.UTF8Encoding]::new($false))) {
            if ($line -match '^latest_version=(.+)$') {
                $latest = $matches[1].Trim()
                break
            }
        }
    } catch {}
    $cur = Get-VpnClientVersion
    if ($latest -and (Test-VpnVersionGreater -Remote $latest -Local $cur)) {
        Write-Host "Доступно обновление mihomo-lite: v$latest (текущая: v$cur) — выполните: vpn upgrade" -ForegroundColor Cyan
    }
}

function Invoke-VpnCheckAndPromptUpdate {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$CfgPath)
    if (-not (Test-VpnUpdateCheckEnabled -MihomoDir $MihomoDir)) { return }
    $latest = Get-VpnRemoteClientVersion -TimeoutSec 3
    if ($latest) {
        Write-VpnUpdateState -MihomoDir $MihomoDir -Latest $latest
    } else {
        $stateFile = Join-Path $MihomoDir "client-update.state"
        if (Test-Path -LiteralPath $stateFile) {
            try {
                foreach ($line in [System.IO.File]::ReadAllLines($stateFile, [System.Text.UTF8Encoding]::new($false))) {
                    if ($line -match '^latest_version=(.+)$') {
                        $latest = $matches[1].Trim()
                        break
                    }
                }
            } catch {}
        }
    }
    $cur = Get-VpnClientVersion
    if ($latest -and (Test-VpnVersionGreater -Remote $latest -Local $cur)) {
        Write-Host "Доступно обновление mihomo-lite: v$latest (текущая: v$cur)" -ForegroundColor Cyan
        $interactive = $false
        try { $interactive = [Environment]::UserInteractive -and (-not [Console]::IsInputRedirected) } catch {}
        if ($interactive) {
            $ans = (Read-Host "Обновить сейчас? [y/N]").Trim()
            if ($ans -in @("y", "Y", "yes", "YES", "д", "Д", "да", "ДА")) {
                Invoke-VpnUpgrade -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath -Target "client"
            }
        } else {
            Write-Host "Выполните: vpn upgrade" -ForegroundColor Cyan
        }
    }
}

function Invoke-VpnStartupUpdateCheck {
    param([string]$MihomoDir)
    if (-not (Test-VpnUpdateCheckEnabled -MihomoDir $MihomoDir)) { return }
    $latest = Get-VpnRemoteClientVersion -TimeoutSec 5
    if (-not $latest) { return }
    Write-VpnUpdateState -MihomoDir $MihomoDir -Latest $latest
    $cur = Get-VpnClientVersion
    if (-not (Test-VpnVersionGreater -Remote $latest -Local $cur)) { return }
    $vpnPs1 = if ($script:VpnScriptPath) { $script:VpnScriptPath } else { Join-Path $script:VpnBaseDir "vpn.ps1" }
    $escVpn = $vpnPs1.Replace("'", "''")
    Start-Process -FilePath "powershell.exe" -ArgumentList "-NoProfile -ExecutionPolicy Bypass -NoExit -Command `". '$escVpn'; vpn update-check prompt`"" | Out-Null
}

function Register-VpnUpdateCheckAutostart {
    $vpnPs1 = if ($script:VpnScriptPath) { $script:VpnScriptPath } else { Join-Path $script:VpnBaseDir "vpn.ps1" }
    $escVpn = $vpnPs1.Replace("'", "''")
    $cmd = "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command `"Start-Sleep -Seconds 5; . '$escVpn'; vpn update-check startup`""
    Set-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "mihomo-lite-update-check" -Value $cmd -ErrorAction SilentlyContinue
}

function Unregister-VpnUpdateCheckAutostart {
    Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "mihomo-lite-update-check" -ErrorAction SilentlyContinue
}

function Invoke-VpnUpdateCheck {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$CfgPath, [string]$Arg = "")
    $sub = if ($Arg) { $Arg.ToLower() } else { "status" }
    $offFile = Join-Path $MihomoDir "update-check.off"
    switch ($sub) {
        "on" {
            Remove-Item -LiteralPath $offFile -Force -ErrorAction SilentlyContinue
            Write-Host "Автопроверка обновлений клиента: включена" -ForegroundColor Green
        }
        "off" {
            if (-not (Test-Path -LiteralPath $MihomoDir)) {
                New-Item -ItemType Directory -Path $MihomoDir -Force | Out-Null
            }
            [System.IO.File]::WriteAllText($offFile, "", [System.Text.UTF8Encoding]::new($false))
            Write-Host "Автопроверка обновлений клиента: выключена"
        }
        "status" {
            if (Test-VpnUpdateCheckEnabled -MihomoDir $MihomoDir) {
                Write-Host "Автопроверка обновлений клиента: включена" -ForegroundColor Green
            } else {
                Write-Host "Автопроверка обновлений клиента: выключена"
            }
        }
        "prompt" {
            Invoke-VpnCheckAndPromptUpdate -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath
        }
        "startup" {
            Invoke-VpnStartupUpdateCheck -MihomoDir $MihomoDir
        }
        default { Write-Host "Использование: vpn update-check <on|off|status>" -ForegroundColor Red }
    }
}

function Invoke-VpnOn {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$CfgPath, [switch]$NoUpdate)
    if (-not (Test-Path $MihomoBin)) {
        Write-Host "mihomo.exe не найден в $MihomoBin" -ForegroundColor Red
        return
    }
    $subFile = Join-Path $MihomoDir "subscription.url"
    if (-not $NoUpdate -and (Test-Path $subFile)) {
        $updOk = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin -TimeoutSec 5
        if (-not $updOk) {
            if (Test-Path $CfgPath) {
                Write-Host "Предупреждение: не удалось обновить подписку, запускаю с текущим конфигом" -ForegroundColor Yellow
            } else {
                Write-Host "Ошибка: не удалось обновить подписку и локальный конфиг не найден ($CfgPath)" -ForegroundColor Red
                return
            }
        }
    }
    if (-not (Test-Path $CfgPath)) {
        Write-Host "Ошибка: конфиг не найден ($CfgPath)" -ForegroundColor Red
        Write-Host "Сначала добавьте подписку: vpn add <URL>"
        return
    }
    if (-not (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
        Start-Process -FilePath $MihomoBin -ArgumentList "-d `"$MihomoDir`"" -Verb RunAs -WindowStyle Hidden
    }
    $started = $false
    $apiReady = $false
    for ($i = 0; $i -lt 6; $i++) {
        try {
            $cfg = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -TimeoutSec 1
            $apiReady = $true
            if ($cfg.tun.enable -eq $true -and $cfg.tun.'auto-route' -eq $true) {
                $started = $true
                break
            }
        } catch {}
        Start-Sleep -Milliseconds 500
    }
    if ($started) {
        & ipconfig.exe /flushdns *> $null
        Write-Host "VPN ON (mihomo TUN)" -ForegroundColor Green
        Invoke-VpnCheckAndPromptUpdate -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath
    } elseif ($apiReady) {
        Write-Host "Ошибка: TUN или автоматическая маршрутизация выключены. Выполните vpn update и vpn restart." -ForegroundColor Red
    } else {
        Write-Host "Ошибка: mihomo не ответил на http://127.0.0.1:9090. Проверьте конфиг: & `"$MihomoBin`" -t -d `"$MihomoDir`"" -ForegroundColor Red
    }
}

function Invoke-VpnOff {
    param()
    try {
        Get-Process -Name mihomo -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction Stop
    } catch {
        Start-Process -FilePath "taskkill" -ArgumentList "/F /IM mihomo.exe" -Verb RunAs -WindowStyle Hidden -Wait
    }
    & ipconfig.exe /flushdns *> $null
    Write-Host "VPN OFF"
}

function Invoke-VpnRestart {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$CfgPath)
    if (-not (Test-Path $CfgPath)) {
        Write-Host "Ошибка: конфиг не найден ($CfgPath)" -ForegroundColor Red
        return
    }
    Invoke-VpnOff
    Start-Sleep -Milliseconds 500
    Invoke-VpnOn -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath -NoUpdate
}

function Invoke-VpnDoctor {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$CfgPath)
    $curP = Get-VpnPreset -MihomoDir $MihomoDir
    $sec  = Get-VpnSecret -MihomoDir $MihomoDir
    Write-Host "=== mihomo-lite doctor ==="
    $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($proc) {
        $ramMb = [math]::Round($proc.WorkingSet64 / 1MB, 1)
        Write-Host ("[OK] Процесс: PID {0} | RAM {1} MB" -f $proc.Id, $ramMb) -ForegroundColor Green
    } else {
        Write-Host "[FAIL] Процесс mihomo не запущен (выполните: vpn on)" -ForegroundColor Red
    }
    if (Test-Path $CfgPath) {
        & $MihomoBin -t -d $MihomoDir *> $null
        if ($LASTEXITCODE -eq 0) {
            Write-Host "[OK] Конфиг валиден ($CfgPath | пресет: $curP)" -ForegroundColor Green
        } else {
            Write-Host "[FAIL] Ошибка в конфиге: $CfgPath" -ForegroundColor Red
        }
    } else {
        Write-Host "[FAIL] Конфиг не найден: $CfgPath (выполните: vpn add <URL>)" -ForegroundColor Red
    }
    try {
        $ver = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/version" -TimeoutSec 2).version
        $cfg = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -TimeoutSec 2
        $authStr = if ($sec) { "защищён токеном" } else { "без токена — выполните vpn update" }
        Write-Host "[OK] API 127.0.0.1:9090 отвечает (mihomo $ver, $authStr)" -ForegroundColor Green
        $tunOn = [bool]$cfg.tun.enable
        $tunState = if ($tunOn) { "включён" } else { "выключен" }
        $sniffState = if ($cfg.sniffing) { "включён" } else { "выключен" }
        $tunTag = if ($tunOn) { "[OK]" } else { "[FAIL]" }
        $tunColor = if ($tunOn) { "Green" } else { "Red" }
        Write-Host "$tunTag TUN: $tunState | Sniffer: $sniffState | Режим: $($cfg.mode)" -ForegroundColor $tunColor
    } catch {
        Write-Host "[FAIL] API 127.0.0.1:9090 недоступен (или неверный api.secret)" -ForegroundColor Red
    }
    & curl.exe -fsSI --max-time 4 "https://ya.ru" *> $null
    if ($LASTEXITCODE -eq 0) { Write-Host "[OK] Доступ к РФ-сайтам (ya.ru) работает" -ForegroundColor Green } else { Write-Host "[WARN] ya.ru не ответил за 4с" -ForegroundColor Yellow }
    & curl.exe -fsSI --max-time 4 "https://www.gstatic.com/generate_204" *> $null
    if ($LASTEXITCODE -eq 0) { Write-Host "[OK] Доступ к зарубежным сайтам работает" -ForegroundColor Green } else { Write-Host "[WARN] gstatic.com не ответил за 4с" -ForegroundColor Yellow }
}

function Invoke-VpnStatus {
    param([string]$MihomoDir)
    $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $proc) {
        Write-Host "mihomo: stopped"
        return
    }
    $ramMb = [math]::Round($proc.WorkingSet64 / 1MB, 1)
    $cpuSec = if ($null -ne $proc.CPU) { [math]::Round($proc.CPU, 1) } else { 0 }
    $curP = Get-VpnPreset -MihomoDir $MihomoDir
    Write-Host ("PID {0} | CPU {1}s | RAM {2} MB" -f $proc.Id, $cpuSec, $ramMb)
    $CfgPath = Join-Path $MihomoDir "config.yaml"
    $ageStr = ""
    if (Test-Path $CfgPath) {
        $mins = [int](((Get-Date) - (Get-Item $CfgPath).LastWriteTime).TotalMinutes)
        $ageStr = if ($mins -lt 60) { " | Обновлён: $mins мин. назад" } elseif ($mins -lt 1440) { " | Обновлён: $([int][math]::Floor($mins / 60)) ч. назад" } else { " | Обновлён: $([int][math]::Floor($mins / 1440)) дн. назад" }
    }
    try {
        $cfg = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs"
        $rules = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/rules").rules
        $proxies = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies").proxies
        Write-Host ("Режим: {0} | Пресет: {1} | Правил: {2}{3}" -f $cfg.mode, $curP, $rules.Count, $ageStr)

        $logFile = Join-Path $MihomoDir "autoupdate.log"
        if (Test-Path $logFile) {
            $lastLn = Get-Content $logFile | Where-Object { $_.Trim() } | Select-Object -Last 1
            if ($lastLn -and $lastLn -like "*[ERROR]*") {
                Write-Host "[!] Последнее автообновление завершилось с ошибкой: $lastLn" -ForegroundColor Yellow
            }
        }

        $mainGroup = Resolve-VpnGroupName -Proxies $proxies
        $cur = $mainGroup
        $chain = @()
        $visited = @{}
        while ($proxies.PSObject.Properties[$cur] -and $proxies.$cur.now -and -not $visited.ContainsKey($cur)) {
            $visited[$cur] = $true
            $nxt = $proxies.$cur.now
            $chain += $nxt
            $cur = $nxt
        }
        $server = if ($chain.Count -gt 0) { $chain[-1] } else { $mainGroup }
        $ping = "—"
        try {
            $enc = [uri]::EscapeDataString($server)
            $d = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies/$enc/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000"
            $ping = "$($d.delay) ms"
        } catch {}
        Write-Host ("Сервер ({0}): {1}" -f $mainGroup, ($chain -join " -> "))
        Write-Host ("Пинг: {0}" -f $ping)
    } catch {
        Write-Host "API недоступен (http://127.0.0.1:9090)"
    }
    Show-VpnClientUpdateHint -MihomoDir $MihomoDir
}

function Get-VpnLauncher {
    param([string]$MihomoDir)
    $source = Get-Item -LiteralPath (Join-Path $script:VpnBaseDir "Launcher.cs") -ErrorAction Stop
    $launcher = Join-Path $MihomoDir "mihomo-lite-launcher.exe"
    $existing = Get-Item -LiteralPath $launcher -ErrorAction SilentlyContinue
    if ($existing -and $existing.LastWriteTimeUtc -ge $source.LastWriteTimeUtc) {
        return $launcher
    }

    # Use the .NET Framework compiler available with Windows PowerShell, including from pwsh.
    $compiler = Join-Path $env:SystemRoot "Microsoft.NET\Framework\v4.0.30319\csc.exe"
    if (-not (Test-Path -LiteralPath $compiler)) {
        throw "Для сборки программы запуска нужен компилятор .NET Framework 4.x ($compiler)."
    }
    New-Item -ItemType Directory -Force -Path $MihomoDir -ErrorAction Stop | Out-Null
    $tempExe = Join-Path $MihomoDir ("launcher-" + [guid]::NewGuid().ToString("N") + ".exe")
    try {
        $output = & $compiler /nologo /target:winexe /optimize+ "/out:$tempExe" $source.FullName
        if ($LASTEXITCODE -ne 0) { throw "Ошибка сборки программы запуска: $output" }
        Move-Item -LiteralPath $tempExe -Destination $launcher -Force -ErrorAction Stop
    } finally {
        Remove-Item -LiteralPath $tempExe -Force -ErrorAction SilentlyContinue
    }
    return $launcher
}

function Get-VpnTrayExe {
    param([string]$MihomoDir)
    $source = Get-Item -LiteralPath (Join-Path $script:VpnBaseDir "Tray.cs") -ErrorAction Stop
    $trayExe = Join-Path $MihomoDir "mihomo-tray.exe"
    $existing = Get-Item -LiteralPath $trayExe -ErrorAction SilentlyContinue
    if ($existing -and $existing.LastWriteTimeUtc -ge $source.LastWriteTimeUtc) {
        return $trayExe
    }

    $compiler = Join-Path $env:SystemRoot "Microsoft.NET\Framework\v4.0.30319\csc.exe"
    if (-not (Test-Path -LiteralPath $compiler)) {
        throw "Для сборки трея нужен компилятор .NET Framework 4.x ($compiler)."
    }
    New-Item -ItemType Directory -Force -Path $MihomoDir -ErrorAction Stop | Out-Null
    $tempExe = Join-Path $MihomoDir ("tray-" + [guid]::NewGuid().ToString("N") + ".exe")
    try {
        $output = & $compiler /nologo /target:winexe /optimize+ /codepage:65001 `
            /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.Web.Extensions.dll `
            "/out:$tempExe" $source.FullName
        if ($LASTEXITCODE -ne 0) { throw "Ошибка сборки трея: $output" }
        Move-Item -LiteralPath $tempExe -Destination $trayExe -Force -ErrorAction Stop
    } finally {
        Remove-Item -LiteralPath $tempExe -Force -ErrorAction SilentlyContinue
    }
    return $trayExe
}

function Get-VpnTrayProcessIds {
    $ids = @()
    try {
        $nativeProcs = @(Get-Process -Name "mihomo-tray" -ErrorAction SilentlyContinue)
        foreach ($p in $nativeProcs) { $ids += [int]$p.Id }
    } catch {}
    try {
        $legacyProcs = @(Get-CimInstance Win32_Process -Filter "Name='powershell.exe' OR Name='pwsh.exe'" -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -like "*tray.ps1*" })
        foreach ($p in $legacyProcs) { $ids += [int]$p.ProcessId }
    } catch {}
    return @($ids | Sort-Object -Unique)
}

function Invoke-VpnAutostart {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$Arg = "")
    $sub = if ($Arg) { $Arg.ToLower() } else { "status" }
    $taskName = "mihomo-lite-autostart"
    switch ($sub) {
        "on" {
            $regScript = Join-Path $MihomoDir "autostart-setup.ps1"
            $launcher = Get-VpnLauncher -MihomoDir $MihomoDir
            $escLauncher = $launcher.Replace("'", "''")
            $escBin = $MihomoBin.Replace("'", "''")
            $escDir = $MihomoDir.Replace("'", "''")
            $setupCode = @"
`$ErrorActionPreference = 'Stop'
`$action   = New-ScheduledTaskAction -Execute '$escLauncher' -Argument 'core "$escBin"' -WorkingDirectory '$escDir'
`$trigger  = New-ScheduledTaskTrigger -AtLogOn
`$trigger.Delay = 'PT5S'
`$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -StartWhenAvailable
`$principal = New-ScheduledTaskPrincipal -UserId ([System.Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Highest
Register-ScheduledTask -TaskName '$taskName' -Action `$action -Trigger `$trigger -Settings `$settings -Principal `$principal -Force | Out-Null
"@
            [System.IO.File]::WriteAllText($regScript, $setupCode, [System.Text.UTF8Encoding]::new($true))
            try {
                $setup = Start-Process -FilePath "powershell.exe" -ArgumentList "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$regScript`"" -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop
                if ($setup.ExitCode -ne 0) { throw "Не удалось зарегистрировать задачу $taskName (код $($setup.ExitCode))." }
            } finally {
                Remove-Item -LiteralPath $regScript -Force -ErrorAction SilentlyContinue
            }
            Remove-Item -LiteralPath (Join-Path $MihomoDir "mihomo-launch.vbs") -Force -ErrorAction SilentlyContinue
            Write-Host "Автозапуск VPN включён (скрыто, задержка 5с)" -ForegroundColor Green
            Register-VpnUpdateCheckAutostart
            $trayRunning = @(Get-VpnTrayProcessIds)
            $trayAutostart = Get-ItemPropertyValue -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "mihomo-lite-tray" -ErrorAction SilentlyContinue
            if ($trayAutostart -or $trayRunning.Count -gt 0) {
                Invoke-VpnTray -MihomoDir $MihomoDir -Arg "autostart" -Rest @("on")
            }
        }
        "off" {
            Start-Process -FilePath "schtasks.exe" -ArgumentList "/Delete /TN `"$taskName`" /F" -Verb RunAs -WindowStyle Hidden -Wait
            Unregister-VpnUpdateCheckAutostart
            Remove-Item (Join-Path $MihomoDir "mihomo-launch.vbs") -Force -ErrorAction SilentlyContinue
            Write-Host "Автозапуск VPN выключен"
        }
        "status" {
            & schtasks.exe /Query /TN $taskName *> $null
            if ($LASTEXITCODE -eq 0) { Write-Host "Автозапуск VPN: включён" -ForegroundColor Green } else { Write-Host "Автозапуск VPN: выключен" }
        }
        default { Write-Host "Использование: vpn autostart <on|off|status>" -ForegroundColor Red }
    }
}

function Invoke-VpnAutoupdate {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$Arg = "", [string[]]$Rest = @())
    $sub = if ($Arg) { $Arg.ToLower() } else { "status" }
    $hoursArg = if ($Rest.Count -gt 0) { $Rest[0] } else { "" }
    $hours = 2
    if ($sub -match "^\d+$") {
        $hoursArg = $sub
        $sub = "on"
    }
    if ($sub -eq "on" -and $hoursArg) {
        if ($hoursArg -notmatch "^\d+$" -or [int]$hoursArg -lt 1 -or [int]$hoursArg -gt 720) {
            Write-Host "Ошибка: укажите интервал в часах от 1 до 720 (например: vpn autoupdate on 4)" -ForegroundColor Red
            return
        }
        $hours = [int]$hoursArg
    }

    $taskName  = "mihomo-lite-autoupdate"
    $logFile   = Join-Path $MihomoDir "autoupdate.log"
    $hoursFile = Join-Path $MihomoDir "autoupdate.hours"
    $runScript = Join-Path $MihomoDir "autoupdate-run.ps1"
    $curH = if (Test-Path $hoursFile) { (Get-Content $hoursFile -Raw).Trim() } else { "2" }
    $sp = if ($script:VpnScriptPath) { $script:VpnScriptPath } else { Join-Path $HOME "Developments\mihomo-lite\windows\vpn.ps1" }

    switch ($sub) {
        "on" {
            New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
            $escSp  = $sp.Replace("'", "''")
            $escDir = $MihomoDir.Replace("'", "''")
            $escBin = $MihomoBin.Replace("'", "''")
            $escLog = $logFile.Replace("'", "''")
            $runnerCode = @"
. '$escSp'
if (-not (Import-VpnModules)) { exit 1 }
`$ok = Update-MihomoConfigAndReload -MihomoDir '$escDir' -MihomoBin '$escBin'
`$ts = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
if (`$ok) {
    Add-Content -Path '$escLog' -Value "[OK] `$ts"
} else {
    Add-Content -Path '$escLog' -Value "[ERROR] `$ts update failed"
}
"@
            [System.IO.File]::WriteAllText($runScript, $runnerCode, [System.Text.UTF8Encoding]::new($true))
            [System.IO.File]::WriteAllText($hoursFile, "$hours`n", [System.Text.UTF8Encoding]::new($false))

            $created = $false
            $errDetail = ""
            try {
                $action   = New-ScheduledTaskAction -Execute "powershell.exe" -Argument "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$runScript`""
                $trigger  = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(5) -RepetitionInterval (New-TimeSpan -Hours $hours) -RepetitionDuration (New-TimeSpan -Days 3650)
                $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
                Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $trigger -Settings $settings -Force -ErrorAction Stop | Out-Null
                $created = $true
            } catch {
                $errDetail = $_.Exception.Message
            }

            if (-not $created) {
                $escRun = $runScript.Replace("'", "''")
                $trCmd = "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command `"& '$escRun'`""
                $scArgs = if ($hours -le 23) {
                    @("/Create", "/TN", $taskName, "/TR", $trCmd, "/SC", "HOURLY", "/MO", "$hours", "/F")
                } else {
                    $days = [Math]::Max(1, [int][Math]::Round($hours / 24.0))
                    @("/Create", "/TN", $taskName, "/TR", $trCmd, "/SC", "DAILY", "/MO", "$days", "/F")
                }
                $schOut = & schtasks.exe @scArgs 2>&1
                if ($LASTEXITCODE -eq 0) {
                    $created = $true
                } else {
                    $errDetail = ($schOut -join " ")
                    $argLine = ($scArgs | ForEach-Object { if ($_ -match "\s") { "`"$($_ -replace '"','\"')`"" } else { $_ } }) -join " "
                    Start-Process -FilePath "schtasks.exe" -ArgumentList $argLine -Verb RunAs -WindowStyle Hidden -Wait -ErrorAction SilentlyContinue
                    & schtasks.exe /Query /TN $taskName *> $null
                    if ($LASTEXITCODE -eq 0) { $created = $true }
                }
            }

            if ($created) {
                Write-Host "Автообновление подписки включено: каждые $hours ч. (лог: $logFile)" -ForegroundColor Green
            } else {
                Write-Host "Не удалось создать задачу автообновления: $errDetail" -ForegroundColor Red
            }
        }
        "off" {
            Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue
            & schtasks.exe /Delete /TN $taskName /F *> $null
            Remove-Item $runScript, $hoursFile -Force -ErrorAction SilentlyContinue
            Write-Host "Автообновление подписки выключено"
        }
        "status" {
            & schtasks.exe /Query /TN $taskName *> $null
            if ($LASTEXITCODE -eq 0) {
                Write-Host "Автообновление: включено (каждые $curH ч.)" -ForegroundColor Green
                if (Test-Path $logFile) { Get-Content $logFile | Select-Object -Last 1 | Write-Host }
            } else {
                Write-Host "Автообновление: выключено (включить: vpn autoupdate on [часы], по умолч. 2 ч.)"
            }
        }
        default { Write-Host "Использование: vpn autoupdate <on [часы]|off|status>" -ForegroundColor Red }
    }
}

function Invoke-VpnUpgradeClient {
    param([string]$MihomoDir, [switch]$FromTray, [switch]$ForceRestartTray)
    $repoRoot = Split-Path -Parent $script:VpnBaseDir
    if (-not (Test-Path (Join-Path $repoRoot ".git")) -or -not (Get-Command git -ErrorAction SilentlyContinue)) {
        Write-Host "Пропуск обновления клиента: $repoRoot не является git-репозиторием" -ForegroundColor Yellow
        return $false
    }
    $oldVer = Get-VpnClientVersion
    $oldRev = (& git -C $repoRoot rev-parse HEAD 2>$null)
    Write-Host "Обновляю клиент mihomo-lite (текущая: v$oldVer)..."
    & git -C $repoRoot pull --ff-only
    if ($LASTEXITCODE -ne 0) {
        Write-Host "Не удалось обновить клиент через git pull --ff-only (возможно, есть локальные изменения в $repoRoot)" -ForegroundColor Red
        return $false
    }
    $newVer = Get-VpnClientVersion
    $newRev = (& git -C $repoRoot rev-parse HEAD 2>$null)
    if ($oldRev -ne $newRev -or $ForceRestartTray) {
        if ($oldVer -ne $newVer) {
            Write-Host "Клиент mihomo-lite обновлён: v$oldVer -> v$newVer" -ForegroundColor Green
        } elseif ($oldRev -ne $newRev) {
            Write-Host "Клиент mihomo-lite обновлён (v$newVer)" -ForegroundColor Green
        }
        if (-not $FromTray) {
            $trayPids = @(Get-VpnTrayProcessIds)
            if ($trayPids.Count -gt 0 -or $ForceRestartTray) {
                foreach ($tpid in $trayPids) {
                    if ($tpid -ne $PID) {
                        Stop-Process -Id $tpid -Force -ErrorAction SilentlyContinue
                    }
                }
                Start-Sleep -Milliseconds 300
                try {
                    $trayExe = Get-VpnTrayExe -MihomoDir $MihomoDir
                    $vpnScript = Join-Path $script:VpnBaseDir "vpn.ps1"
                    Start-Process -FilePath $trayExe -ArgumentList "`"$MihomoDir`" `"$vpnScript`""
                    $runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
                    $autoVal = (Get-ItemProperty -Path $runKey -Name "mihomo-lite-tray" -ErrorAction SilentlyContinue)."mihomo-lite-tray"
                    if ($autoVal -and $autoVal -like "*tray.ps1*") {
                        $cmd = '"' + $trayExe + '" "' + $MihomoDir + '" "' + $vpnScript + '"'
                        Set-ItemProperty -Path $runKey -Name "mihomo-lite-tray" -Value $cmd -ErrorAction SilentlyContinue
                    }
                } catch {
                    Write-Host "Предупреждение: не удалось перезапустить трей: $_" -ForegroundColor Yellow
                }
            }
        }
    } else {
        Write-Host "У вас уже установлена последняя версия mihomo-lite (v$newVer)" -ForegroundColor Green
    }
    return $true
}

function Invoke-VpnUpgrade {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$CfgPath, [string]$Target = "")
    $mode = if ($Target) { $Target.ToLower() } else { "all" }
    if ($mode -notin @("all", "client", "core")) {
        Write-Host "Использование: vpn upgrade [client|core]" -ForegroundColor Red
        return
    }
    if ($mode -eq "all" -or $mode -eq "client") {
        Invoke-VpnUpgradeClient -MihomoDir $MihomoDir | Out-Null
    }
    if ($mode -eq "client") { return }

    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "amd64-compatible" }
    $effUrl = & curl.exe -fsSLI -o NUL -w "%{url_effective}" "https://github.com/MetaCubeX/mihomo/releases/latest" 2>$null
    $tag = ($effUrl -split "/")[-1].Trim()
    if (-not $tag -or $tag -notmatch "^v[0-9.]+") {
        Write-Host "Не удалось получить последнюю версию с GitHub" -ForegroundColor Red
        return
    }
    if (Test-Path $MihomoBin) {
        $curVer = (& $MihomoBin -v 2>$null) -join " "
        if ($curVer -like "*$tag*") {
            Write-Host "У вас уже установлена последняя версия mihomo ($tag)" -ForegroundColor Green
            return
        }
    }
    $zipName = "mihomo-windows-$arch-$tag.zip"
    $dlUrl = "https://github.com/MetaCubeX/mihomo/releases/download/$tag/$zipName"
    $tmpZip = Join-Path $env:TEMP $zipName
    $tmpDir = Join-Path $env:TEMP "mihomo_upgrade"
    Write-Host "Скачиваю mihomo $tag..."
    & curl.exe -fsSL $dlUrl -o $tmpZip
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $tmpZip)) {
        Write-Host "Ошибка скачивания $dlUrl" -ForegroundColor Red
        return
    }
    $expectedSha = ""
    try {
        $relJson = & curl.exe -fsSL -H "User-Agent: mihomo-lite" "https://api.github.com/repos/MetaCubeX/mihomo/releases/tags/$tag" 2>$null
        if ($LASTEXITCODE -eq 0 -and $relJson) {
            $relObj = ($relJson -join "`n") | ConvertFrom-Json
            $asset = $relObj.assets | Where-Object { $_.name -eq $zipName } | Select-Object -First 1
            if ($asset -and $asset.digest -match "^sha256:([0-9a-fA-F]{64})$") {
                $expectedSha = $Matches[1].ToLowerInvariant()
            }
        }
    } catch {}
    if ($expectedSha) {
        $actualSha = (Get-FileHash -LiteralPath $tmpZip -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actualSha -ne $expectedSha) {
            Write-Host "Ошибка: не совпала контрольная сумма SHA-256 для $zipName!" -ForegroundColor Red
            Remove-Item $tmpZip -Force -ErrorAction SilentlyContinue
            return
        }
    } else {
        Write-Host "Предупреждение: не удалось получить SHA-256 из GitHub API, пропускаю проверку хеша" -ForegroundColor Yellow
    }
    if (Test-Path $tmpDir) { Remove-Item $tmpDir -Recurse -Force }
    Expand-Archive -Path $tmpZip -DestinationPath $tmpDir -Force
    $exeFile = Get-ChildItem -Path $tmpDir -Filter "*.exe" | Select-Object -First 1
    & $exeFile.FullName -v *> $null
    if ($LASTEXITCODE -ne 0) {
        Write-Host "Ошибка: скачанный mihomo.exe не прошёл проверку" -ForegroundColor Red
        Remove-Item $tmpZip, $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
        return
    }
    $wasRunning = [bool](Get-Process -Name mihomo -ErrorAction SilentlyContinue)
    if ($wasRunning) { Invoke-VpnOff; Start-Sleep -Milliseconds 500 }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $MihomoBin) | Out-Null
    Move-Item -Path $exeFile.FullName -Destination $MihomoBin -Force
    Remove-Item $tmpZip, $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host "mihomo обновлён до $tag" -ForegroundColor Green
    if ($wasRunning) { Invoke-VpnOn -MihomoDir $MihomoDir -MihomoBin $MihomoBin -CfgPath $CfgPath -NoUpdate }
}


function Invoke-VpnTray {
    param([string]$MihomoDir, [string]$Arg = "", [string[]]$Rest = @())
    $sub = if ($Arg) { $Arg.ToLower() } else { "on" }
    $traySource = Join-Path $script:VpnBaseDir "Tray.cs"
    $vpnScript = Join-Path $script:VpnBaseDir "vpn.ps1"
    $runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
    $runName = "mihomo-lite-tray"

    switch ($sub) {
        "on" {
            if (-not (Test-Path -LiteralPath $traySource)) {
                Write-Host "Ошибка: не найден $traySource" -ForegroundColor Red
                return
            }
            $existing = @(Get-VpnTrayProcessIds)
            if ($existing.Count -gt 0) {
                Write-Host "Иконка в трее уже запущена (PID: $($existing -join ', '))"
                return
            }
            try {
                $trayExe = Get-VpnTrayExe -MihomoDir $MihomoDir
            } catch {
                Write-Host $_ -ForegroundColor Red
                return
            }
            Start-Process -FilePath $trayExe -ArgumentList "`"$MihomoDir`" `"$vpnScript`""
            Write-Host "Иконка mihomo-lite запущена в трее" -ForegroundColor Green
            & schtasks.exe /Query /TN "mihomo-lite-autostart" *> $null
            if ($LASTEXITCODE -eq 0) {
                Invoke-VpnTray -MihomoDir $MihomoDir -Arg "autostart" -Rest @("on")
            }
        }
        "off" {
            $pids = @(Get-VpnTrayProcessIds)
            if ($pids.Count -eq 0) {
                Write-Host "Иконка в трее не запущена"
            } else {
                foreach ($tpid in $pids) {
                    Stop-Process -Id $tpid -Force -ErrorAction SilentlyContinue
                }
                Write-Host "Иконка в трее закрыта"
            }
        }
        "status" {
            $pids = @(Get-VpnTrayProcessIds)
            if ($pids.Count -gt 0) {
                Write-Host "Трей: запущен (PID: $($pids -join ', '))" -ForegroundColor Green
            } else {
                Write-Host "Трей: не запущен (запустить: vpn tray on)"
            }
            $autoVal = (Get-ItemProperty -Path $runKey -Name $runName -ErrorAction SilentlyContinue).$runName
            if ($autoVal) {
                Write-Host "Автозапуск трея: включён" -ForegroundColor Green
            } else {
                Write-Host "Автозапуск трея: выключен (включить: vpn tray autostart on)"
            }
        }
        "autostart" {
            $asSub = if ($Rest.Count -gt 0) { $Rest[0].ToLower() } else { "status" }
            switch ($asSub) {
                "on" {
                    $trayExe = Get-VpnTrayExe -MihomoDir $MihomoDir
                    $command = '"' + $trayExe + '" "' + $MihomoDir + '" "' + $vpnScript + '"'
                    Set-ItemProperty -Path $runKey -Name $runName -Value $command -ErrorAction Stop
                    Remove-Item -LiteralPath (Join-Path $MihomoDir "tray-launch.vbs") -Force -ErrorAction SilentlyContinue
                    Write-Host "Автозапуск иконки в трее включён (нативный exe, без окна консоли)" -ForegroundColor Green
                }
                "off" {
                    Remove-ItemProperty -Path $runKey -Name $runName -ErrorAction SilentlyContinue
                    Remove-Item (Join-Path $MihomoDir "tray-launch.vbs") -Force -ErrorAction SilentlyContinue
                    Write-Host "Автозапуск иконки в трее выключен"
                }
                "status" {
                    $autoVal = (Get-ItemProperty -Path $runKey -Name $runName -ErrorAction SilentlyContinue).$runName
                    if ($autoVal) {
                        Write-Host "Автозапуск трея: включён" -ForegroundColor Green
                    } else {
                        Write-Host "Автозапуск трея: выключен (включить: vpn tray autostart on)"
                    }
                }
                default { Write-Host "Использование: vpn tray autostart <on|off|status>" -ForegroundColor Red }
            }
        }
        default { Write-Host "Использование: vpn tray <on|off|status|autostart [on|off|status]>" -ForegroundColor Red }
    }
}

function Invoke-VpnUninstall {
    param([string]$MihomoDir)
    $ans = Read-Host "Удалить mihomo-lite (задачи, конфиги в $MihomoDir и строку из `$PROFILE)? [y/N]"
    if ($ans -notin @("y", "Y", "yes", "YES")) {
        Write-Host "Отменено."
        return
    }
    Invoke-VpnOff
    Invoke-VpnTray -MihomoDir $MihomoDir -Arg "off" | Out-Null
    Invoke-VpnTray -MihomoDir $MihomoDir -Arg "autostart" -Rest @("off") | Out-Null
    Unregister-VpnUpdateCheckAutostart
    Start-Process -FilePath "schtasks.exe" -ArgumentList "/Delete /TN `"mihomo-lite-autostart`" /F" -Verb RunAs -WindowStyle Hidden -Wait -ErrorAction SilentlyContinue
    & schtasks.exe /Delete /TN "mihomo-lite-autoupdate" /F *> $null
    if (Test-Path $MihomoDir) {
        Remove-Item -Path $MihomoDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path $PROFILE) {
        $spPattern = if ($script:VpnScriptPath) { $script:VpnScriptPath } else { "windows\vpn.ps1" }
        $pLines = @(Get-Content -Path $PROFILE | Where-Object {
            $_ -notlike "*mihomo-lite*vpn.ps1*" -and $_ -notlike "*windows\vpn.ps1*" -and $_ -notlike "*$spPattern*"
        })
        [System.IO.File]::WriteAllLines($PROFILE, [string[]]$pLines, [System.Text.UTF8Encoding]::new($true))
        Write-Host "Удалена строка подключения из $PROFILE"
    }
    Write-Host "mihomo-lite удалён." -ForegroundColor Green
}

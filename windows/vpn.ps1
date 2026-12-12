# Lightweight mihomo VPN (TUN mode) for Windows PowerShell (zero external dependencies)
function Invoke-MihomoReload {
    param([string]$CfgPath)
    if (-not (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
        return $false
    }
    try {
        $body = (@{ path = $CfgPath } | ConvertTo-Json -Compress)
        Invoke-RestMethod -Method Put -Uri "http://127.0.0.1:9090/configs?force=true" -Body $body -ContentType "application/json" -TimeoutSec 5 | Out-Null
        Write-Host "mihomo перезагружен с новым конфигом" -ForegroundColor Green
        return $true
    } catch {
        Write-Host "Внимание: mihomo запущен, но API (http://127.0.0.1:9090) не ответил. Выполните: vpn restart" -ForegroundColor Yellow
        return $false
    }
}

function Show-VpnHelp {
    @"
Использование: vpn <команда>

Команды:
  on                    Запустить VPN (mihomo TUN)
  off                   Остановить VPN
  restart               Перезапустить VPN (сброс памяти)
  status                Статус, сервер, пинг, RAM/CPU (по умолчанию)
  add <URL>             Добавить или заменить ссылку подписки
  update                Обновить подписку и перезагрузить конфиг
  ui                    Открыть веб-панель (http://127.0.0.1:9090/ui)
  rule list             Показать свои маршруты (с номерами)
  rule add "<правило>"  Добавить маршрут (откат при ошибке)
  rule rm <номер|текст> Удалить маршрут по номеру или подстроке
  rule edit             Открыть custom-rules.txt в Блокноте
  rule apply            Применить изменения из custom-rules.txt
  help                  Показать эту справку
"@ | Write-Host
}

function Update-MihomoConfig {
    param(
        [string]$MihomoDir,
        [string]$MihomoBin,
        [string]$NewUrl = ""
    )

    $UrlFile = Join-Path $MihomoDir "subscription.url"
    $CfgPath = Join-Path $MihomoDir "config.yaml"
    $NewCfg  = Join-Path $MihomoDir "config.yaml.new"
    $BakCfg  = Join-Path $MihomoDir "config.yaml.bak"

    $Url = ""
    if ($NewUrl) {
        if (-not ($NewUrl -match "^https?://")) {
            Write-Host "Ошибка: укажите корректную ссылку http:// или https://" -ForegroundColor Red
            return $false
        }
        $Url = $NewUrl.Trim()
    } else {
        if (-not (Test-Path $UrlFile)) {
            Write-Host "Не найден файл со ссылкой: $UrlFile" -ForegroundColor Red
            Write-Host "Добавьте подписку командой: vpn add <URL>"
            return $false
        }
        $Url = (Get-Content -Path $UrlFile -Raw).Trim()
    }

    New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null

    $Hwid = ""
    try {
        $Hwid = (Get-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Cryptography" -Name "MachineGuid" -ErrorAction Stop).MachineGuid
    } catch {}

    Write-Host "Скачиваю свежую подписку..."
    $RawFile = Join-Path $MihomoDir "raw.tmp"
    $text = ""
    $curlOut = ""
    $uaList = @(
        @{ ua = "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos"; hwid = $true },
        @{ ua = "clash-verge/v2.0.0"; hwid = $false },
        @{ ua = "mihomo/1.19.35"; hwid = $false },
        @{ ua = "Happ/2.0"; hwid = $false },
        @{ ua = "v2rayN/6.60"; hwid = $false },
        @{ ua = "HiddifyNext/2.0.5"; hwid = $false }
    )
    $curlCfgLine = "url = `"$Url`""
    foreach ($entry in $uaList) {
        if (Test-Path $RawFile) { Remove-Item $RawFile -Force }
        $args = @("-fsSL", "-K", "-", "-A", $entry.ua, "--max-time", "20", "-o", $RawFile)
        if ($entry.hwid) {
            $args += @("-H", "x-hwid: $Hwid", "-H", "x-device-os: Windows", "-H", "x-ver-os: $([System.Environment]::OSVersion.Version.ToString())", "-H", "x-device-model: PC")
        }
        $curlOut = $curlCfgLine | & curl.exe @args 2>&1
        if ($LASTEXITCODE -eq 0 -and (Test-Path $RawFile)) {
            $candidate = [System.IO.File]::ReadAllText($RawFile, [System.Text.UTF8Encoding]::new($false))
            $text = $candidate
            if ($candidate -match "proxies:" -or $candidate -match "proxy-providers:") {
                break
            }
            if ($candidate -match "(?m)^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://") {
                break
            }
            try {
                $b64 = $candidate.Trim() -replace "\s", ""
                $pad = $b64.Length % 4
                if ($pad -gt 0) { $b64 += "=" * (4 - $pad) }
                $decoded = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String($b64))
                if ($decoded -match "(?m)^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://") {
                    break
                }
            } catch {}
        }
    }
    if (Test-Path $RawFile) { Remove-Item $RawFile -Force }

    if (-not $text) {
        Write-Host "Ошибка скачивания: $curlOut" -ForegroundColor Red
        return $false
    }

    if ($text -notmatch "proxies:" -and $text -notmatch "proxy-providers:") {
        $isUriList = ($text -match "(?m)^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://")
        if (-not $isUriList) {
            try {
                $b64 = $text.Trim() -replace "\s", ""
                $pad = $b64.Length % 4
                if ($pad -gt 0) { $b64 += "=" * (4 - $pad) }
                $decoded = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String($b64))
                if ($decoded -match "(?m)^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://") {
                    $isUriList = $true
                }
            } catch {}
        }

        if (-not $isUriList) {
            $preview = $text.Substring(0, [Math]::Min(160, $text.Length)).Replace("`r", "").Replace("`n", " ")
            Write-Host "Ошибка: сервер вернул неизвестный формат (не Clash YAML и не V2Ray/base64):" -ForegroundColor Red
            Write-Host "  $preview" -ForegroundColor DarkGray
            return $false
        }

        Write-Host "Обнаружена V2Ray/base64 подписка — создаю лёгкий Clash-конфиг..." -ForegroundColor Cyan
        $SubFile = Join-Path $MihomoDir "sub.txt"
        [System.IO.File]::WriteAllText($SubFile, $text.Trim() + "`n", [System.Text.UTF8Encoding]::new($false))
        $text = @"
mixed-port: 7890
allow-lan: false
mode: rule
log-level: error
ipv6: false
find-process-mode: off
geodata-loader: memconservative
external-controller: 127.0.0.1:9090
external-controller-cors:
  allow-origins:
    - "*"
  allow-private-network: true
external-ui: ui
external-ui-url: "https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip"
tun:
  enable: true
  stack: mixed
  dns-hijack:
    - any:53
  auto-route: true
  auto-detect-interface: true
  strict-route: false
dns:
  enable: true
  ipv6: false
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  nameserver:
    - 1.1.1.1
    - 8.8.8.8
sniffer:
  enable: true
  override-destination: true
  sniff:
    TLS:
      ports: [443, 8443]
    HTTP:
      ports: [80, 8080-8880]
    QUIC:
      ports: [443, 8443]
proxy-providers:
  sub:
    type: file
    path: ./sub.txt
    health-check:
      enable: true
      url: https://www.gstatic.com/generate_204
      interval: 300
      lazy: true
proxy-groups:
  - name: PROXY
    type: select
    use:
      - sub
rules:
  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve
  - IP-CIDR,10.0.0.0/8,DIRECT,no-resolve
  - IP-CIDR,172.16.0.0/12,DIRECT,no-resolve
  - IP-CIDR,192.168.0.0/16,DIRECT,no-resolve
  - OR,((DST-PORT,5223),(DOMAIN-SUFFIX,push.apple.com)),DIRECT
  - OR,((DST-PORT,5228-5230),(DOMAIN-KEYWORD,mtalk),(DOMAIN-SUFFIX,fcm.googleapis.com)),DIRECT
  - DOMAIN-SUFFIX,ru,DIRECT
  - DOMAIN-SUFFIX,su,DIRECT
  - DOMAIN-SUFFIX,xn--p1ai,DIRECT
  - MATCH,PROXY
"@
    } else {
        $text = [regex]::Replace($text, "(?m)^unified-delay:\s*\S+", "unified-delay: false")
        $text = [regex]::Replace($text, "(?m)^log-level:\s*\S+", "log-level: error")
        $text = [regex]::Replace($text, "(?m)^tcp-concurrent:\s*\S+", "tcp-concurrent: false")

        foreach ($k in @("external-ui", "external-ui-url", "find-process-mode", "geodata-loader")) {
            $text = [regex]::Replace($text, "(?m)^${k}:.*\r?\n?", "")
        }

        $extraLines = @(
            "external-ui: ui",
            'external-ui-url: "https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip"',
            "find-process-mode: off",
            "geodata-loader: memconservative"
        )
        if ($text -notmatch "(?m)^external-controller-cors:") {
            $extraLines = @(
                "external-controller-cors:",
                "  allow-origins:",
                '    - "*"',
                "  allow-private-network: true"
            ) + $extraLines
        }
        if ($text -notmatch "(?m)^sniffer:") {
            $extraLines += @(
                "sniffer:",
                "  enable: true",
                "  override-destination: true",
                "  sniff:",
                "    TLS:",
                "      ports: [443, 8443]",
                "    HTTP:",
                "      ports: [80, 8080-8880]",
                "    QUIC:",
                "      ports: [443, 8443]"
            )
        }
        $extra = $extraLines -join "`n"

        if ($text -match "(?m)^external-controller:") {
            $text = [regex]::Replace($text, "(?m)^(external-controller:\s*.*)$", "`$1`n$extra", 1)
        } else {
            $text = "external-controller: 127.0.0.1:9090`n$extra`n$text"
        }

        $text = [regex]::Replace($text, "(?m)(^tun:\r?\n\s+enable:\s*)\S+", "`${1}true", 1)
        $text = [regex]::Replace($text, "(?m)(^sniffer:\r?\n\s+enable:\s*)\S+", "`${1}true", 1)

        if ($text -notmatch "DOMAIN-SUFFIX,ru,") {
            $ruTarget = if ($text -match "name:\s*Российские сайты") { "Российские сайты" } else { "DIRECT" }
            $ruRules = "  - DOMAIN-SUFFIX,ru,$ruTarget`n  - DOMAIN-SUFFIX,su,$ruTarget`n  - DOMAIN-SUFFIX,xn--p1ai,$ruTarget`n"
            $text = [regex]::Replace($text, "(?m)^(\s+-\s+MATCH,)", "$ruRules`$1", 1)
        }
    }

    $CustomRulesFile = Join-Path $MihomoDir "custom-rules.txt"
    if (Test-Path $CustomRulesFile) {
        $customLines = Get-Content -Path $CustomRulesFile | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith("#") }
        if ($customLines.Count -gt 0) {
            $formatted = ($customLines | ForEach-Object {
                if ($_.StartsWith("- ")) { "  $_" } else { "  - $_" }
            }) -join "`n"
            $text = [regex]::Replace($text, "(?m)^(rules:\s*\r?\n)", "`$1$formatted`n", 1)
        }
    }

    [System.IO.File]::WriteAllText($NewCfg, $text, [System.Text.UTF8Encoding]::new($false))

    Write-Host "Проверяю конфиг через mihomo -t..."
    $testOut = & $MihomoBin -t -f $NewCfg -d $MihomoDir 2>&1
    if ($LASTEXITCODE -ne 0) {
        Write-Host "Проверка не прошла! Старый конфиг и ссылка сохранены." -ForegroundColor Red
        $testOut | ForEach-Object { Write-Host $_ }
        Remove-Item $NewCfg -Force
        return $false
    }

    if ($NewUrl) {
        [System.IO.File]::WriteAllText($UrlFile, $Url + "`n", [System.Text.UTF8Encoding]::new($false))
        Write-Host "Ссылка подписки сохранена в $UrlFile"
    }

    if (Test-Path $CfgPath) { Move-Item -Path $CfgPath -Destination $BakCfg -Force }
    Move-Item -Path $NewCfg -Destination $CfgPath -Force
    Write-Host "Конфиг обновлён успешно!" -ForegroundColor Green
    return $true
}

function vpn {
    param(
        [Parameter(Position = 0)][string]$Action = "status",
        [Parameter(Position = 1)][string]$Arg = "",
        [Parameter(Position = 2, ValueFromRemainingArguments = $true)][string[]]$Rest = @()
    )

    $MihomoDir = Join-Path $env:LOCALAPPDATA "mihomo"
    $MihomoBin = (Get-Command mihomo -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue)
    if (-not $MihomoBin) {
        $MihomoBin = Join-Path $MihomoDir "mihomo.exe"
    }
    $CfgPath = Join-Path $MihomoDir "config.yaml"

    switch ($Action.ToLower()) {
        "on" {
            if (-not (Test-Path $MihomoBin)) {
                Write-Host "mihomo.exe не найден в $MihomoBin" -ForegroundColor Red
                return
            }
            if (-not (Test-Path $CfgPath)) {
                Write-Host "Ошибка: конфиг не найден ($CfgPath)" -ForegroundColor Red
                Write-Host "Сначала добавьте подписку: vpn add <URL>"
                return
            }
            if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                Write-Host "mihomo уже запущен"
                return
            }
            Start-Process -FilePath $MihomoBin -ArgumentList "-d `"$MihomoDir`"" -Verb RunAs -WindowStyle Hidden
            $started = $false
            for ($i = 0; $i -lt 6; $i++) {
                try {
                    Invoke-RestMethod -Uri "http://127.0.0.1:9090/version" -TimeoutSec 1 | Out-Null
                    $started = $true
                    break
                } catch {
                    Start-Sleep -Milliseconds 500
                }
            }
            if ($started) {
                Write-Host "VPN ON (mihomo TUN)" -ForegroundColor Green
            } else {
                Write-Host "Ошибка: mihomo не ответил на http://127.0.0.1:9090. Проверьте конфиг: & `"$MihomoBin`" -t -d `"$MihomoDir`"" -ForegroundColor Red
            }
        }
        "off" {
            try {
                Get-Process -Name mihomo -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction Stop
            } catch {
                Start-Process -FilePath "taskkill" -ArgumentList "/F /IM mihomo.exe" -Verb RunAs -WindowStyle Hidden -Wait
            }
            Write-Host "VPN OFF"
        }
        "restart" {
            vpn off
            Start-Sleep -Milliseconds 500
            vpn on
        }
        "add" {
            if (-not $Arg) {
                Write-Host "Использование: vpn add <ссылка_на_подписку>"
                return
            }
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin -NewUrl $Arg
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                Invoke-MihomoReload -CfgPath $CfgPath | Out-Null
            } elseif ($ok) {
                Write-Host "Подписка добавлена. Запустите VPN: vpn on"
            }
        }
        "update" {
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                Invoke-MihomoReload -CfgPath $CfgPath | Out-Null
            } elseif ($ok) {
                Write-Host "Запустите VPN: vpn on"
            }
        }
        "ui" {
            Start-Process "http://127.0.0.1:9090/ui"
        }
        { $_ -in @("rule", "rules") } {
            $RulesFile = Join-Path $MihomoDir "custom-rules.txt"
            $SubCmd = if ($Arg) { $Arg.ToLower() } else { "list" }
            $RuleVal = if ($Rest.Count -gt 0) { $Rest[0] } else { "" }
            switch ($SubCmd) {
                "add" {
                    if (-not $RuleVal) {
                        Write-Host 'Использование: vpn rule add "DOMAIN-SUFFIX,example.com,DIRECT"'
                        return
                    }
                    New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
                    $hadFile = Test-Path $RulesFile
                    $oldContent = if ($hadFile) { [System.IO.File]::ReadAllText($RulesFile) } else { "" }
                    Add-Content -Path $RulesFile -Value $RuleVal
                    Write-Host "Проверяю правило: $RuleVal"
                    $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
                    if (-not $ok) {
                        if ($hadFile) {
                            [System.IO.File]::WriteAllText($RulesFile, $oldContent, [System.Text.UTF8Encoding]::new($false))
                        } else {
                            Remove-Item $RulesFile -Force -ErrorAction SilentlyContinue
                        }
                        Write-Host "Правило откачено из $RulesFile" -ForegroundColor Yellow
                        return
                    }
                    Write-Host "Правило добавлено: $RuleVal" -ForegroundColor Green
                    if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                        Invoke-MihomoReload -CfgPath $CfgPath | Out-Null
                    }
                }
                { $_ -in @("rm", "remove", "del") } {
                    if (-not $RuleVal) {
                        Write-Host "Использование: vpn rule rm <номер_строки|подстрока>"
                        return
                    }
                    if (-not (Test-Path $RulesFile)) {
                        Write-Host "Кастомных правил нет ($RulesFile)"
                        return
                    }
                    $lines = @(Get-Content -Path $RulesFile)
                    $newLines = @()
                    if ($RuleVal -match "^\d+$") {
                        $idx = [int]$RuleVal
                        for ($i = 0; $i -lt $lines.Count; $i++) {
                            if (($i + 1) -ne $idx) { $newLines += $lines[$i] }
                        }
                    } else {
                        $newLines = @($lines | Where-Object { $_ -notlike "*$RuleVal*" })
                    }
                    if ($newLines.Count -eq $lines.Count) {
                        Write-Host "Совпадений не найдено: $RuleVal" -ForegroundColor Yellow
                        return
                    }
                    [System.IO.File]::WriteAllLines($RulesFile, [string[]]$newLines, [System.Text.UTF8Encoding]::new($false))
                    Write-Host "Правило удалено" -ForegroundColor Green
                    $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
                    if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                        Invoke-MihomoReload -CfgPath $CfgPath | Out-Null
                    }
                }
                "edit" {
                    if (-not (Test-Path $RulesFile)) { New-Item -ItemType File -Force -Path $RulesFile | Out-Null }
                    Start-Process notepad.exe $RulesFile
                }
                "apply" {
                    $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
                    if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                        Invoke-MihomoReload -CfgPath $CfgPath | Out-Null
                    }
                }
                "list" {
                    if (Test-Path $RulesFile) {
                        $i = 1
                        Get-Content $RulesFile | ForEach-Object { Write-Host ("{0,4}  {1}" -f $i, $_); $i++ }
                    } else {
                        Write-Host "Кастомных правил пока нет ($RulesFile)"
                    }
                }
                default {
                    Write-Host "Неизвестная подкоманда: vpn rule $SubCmd" -ForegroundColor Red
                    Write-Host "Доступно: list, add, rm, edit, apply"
                }
            }
        }
        { $_ -in @("help", "-h", "--help") } {
            Show-VpnHelp
        }
        "status" {
            $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
            if (-not $proc) {
                Write-Host "mihomo: stopped"
                return
            }
            $ramMb = [math]::Round($proc.WorkingSet64 / 1MB, 1)
            $cpuSec = if ($null -ne $proc.CPU) { [math]::Round($proc.CPU, 1) } else { 0 }
            Write-Host ("PID {0} | CPU {1}s | RAM {2} MB" -f $proc.Id, $cpuSec, $ramMb)
            try {
                $cfg = Invoke-RestMethod "http://127.0.0.1:9090/configs"
                $rules = (Invoke-RestMethod "http://127.0.0.1:9090/rules").rules
                $proxies = (Invoke-RestMethod "http://127.0.0.1:9090/proxies").proxies
                Write-Host ("Режим: {0} | Правил: {1}" -f $cfg.mode, $rules.Count)

                $mainGroup = if ($proxies.PSObject.Properties["Зарубежные сайты"]) { "Зарубежные сайты" } else { "GLOBAL" }
                if ($mainGroup -eq "GLOBAL") {
                    foreach ($p in $proxies.PSObject.Properties) {
                        if ($p.Value.type -eq "Selector" -and $p.Name -ne "GLOBAL" -and $p.Value.now) {
                            $mainGroup = $p.Name
                            break
                        }
                    }
                }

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
                    $d = Invoke-RestMethod "http://127.0.0.1:9090/proxies/$enc/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000"
                    $ping = "$($d.delay) ms"
                } catch {}
                Write-Host ("Сервер ({0}): {1}" -f $mainGroup, ($chain -join " -> "))
                Write-Host ("Пинг: {0}" -f $ping)
            } catch {
                Write-Host "API недоступен (http://127.0.0.1:9090)"
            }
        }
        default {
            Write-Host "Неизвестная команда: $Action" -ForegroundColor Red
            Show-VpnHelp
        }
    }
}

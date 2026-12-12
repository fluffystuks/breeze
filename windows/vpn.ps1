# Lightweight mihomo VPN (TUN mode) for Windows PowerShell (zero external dependencies)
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

    if ($NewUrl) {
        if (-not ($NewUrl -match "^https?://")) {
            Write-Host "Ошибка: укажите корректную ссылку http:// или https://" -ForegroundColor Red
            return $false
        }
        New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
        [System.IO.File]::WriteAllText($UrlFile, $NewUrl.Trim() + "`n", [System.Text.UTF8Encoding]::new($false))
        Write-Host "Ссылка подписки сохранена в $UrlFile"
    }

    if (-not (Test-Path $UrlFile)) {
        Write-Host "Не найден файл со ссылкой: $UrlFile" -ForegroundColor Red
        Write-Host "Добавьте подписку командой: vpn add <URL>"
        return $false
    }

    $Url = (Get-Content -Path $UrlFile -Raw).Trim()
    $Hwid = ""
    try {
        $Hwid = (Get-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Cryptography" -Name "MachineGuid" -ErrorAction Stop).MachineGuid
    } catch {}

    Write-Host "Скачиваю свежую подписку..."
    $RawFile = Join-Path $MihomoDir "raw.tmp"
    $text = ""
    $uaList = @(
        @{ ua = "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos"; hwid = $true },
        @{ ua = "clash-verge/v2.0.0"; hwid = $false },
        @{ ua = "mihomo/1.19.35"; hwid = $false }
    )
    foreach ($entry in $uaList) {
        if (Test-Path $RawFile) { Remove-Item $RawFile -Force }
        $args = @("-fsSL", "-A", $entry.ua, "--max-time", "20", "-o", $RawFile)
        if ($entry.hwid) {
            $args += @("-H", "x-hwid: $Hwid", "-H", "x-device-os: Windows", "-H", "x-ver-os: $([System.Environment]::OSVersion.Version.ToString())", "-H", "x-device-model: PC")
        }
        $curlOut = & curl.exe @args $Url 2>&1
        if ($LASTEXITCODE -eq 0 -and (Test-Path $RawFile)) {
            $candidate = [System.IO.File]::ReadAllText($RawFile, [System.Text.UTF8Encoding]::new($false))
            if ($candidate -match "proxies:" -or $candidate -match "proxy-providers:") {
                $text = $candidate
                break
            }
            $text = $candidate
        }
    }
    if (Test-Path $RawFile) { Remove-Item $RawFile -Force }

    if (-not $text) {
        Write-Host "Ошибка скачивания: $curlOut" -ForegroundColor Red
        return $false
    }

    if ($text -notmatch "proxies:" -and $text -notmatch "proxy-providers:") {
        $preview = $text.Substring(0, [Math]::Min(160, $text.Length)).Replace("`r", "").Replace("`n", " ")
        Write-Host "Ошибка: сервер вернул не Clash/mihomo YAML (возможно, это V2Ray/base64 или HTML):" -ForegroundColor Red
        Write-Host "  $preview" -ForegroundColor DarkGray
        return $false
    }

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
    $extra = $extraLines -join "`n"

    if ($text -match "(?m)^external-controller:") {
        $text = [regex]::Replace($text, "(?m)^(external-controller:\s*.*)$", "`$1`n$extra", 1)
    } else {
        $text = "external-controller: 127.0.0.1:9090`n$extra`n$text"
    }

    $text = [regex]::Replace($text, "(?m)(^tun:\r?\n\s+enable:\s*)\S+", "`${1}true", 1)
    $text = [regex]::Replace($text, "(?m)(^sniffer:\r?\n\s+enable:\s*)\S+", "`${1}false", 1)

    [System.IO.File]::WriteAllText($NewCfg, $text, [System.Text.UTF8Encoding]::new($false))

    Write-Host "Проверяю конфиг через mihomo -t..."
    $testOut = & $MihomoBin -t -f $NewCfg -d $MihomoDir 2>&1
    if ($LASTEXITCODE -ne 0) {
        Write-Host "Проверка не прошла! Старый конфиг сохранён." -ForegroundColor Red
        $testOut | ForEach-Object { Write-Host $_ }
        Remove-Item $NewCfg -Force
        return $false
    }

    if (Test-Path $CfgPath) { Move-Item -Path $CfgPath -Destination $BakCfg -Force }
    Move-Item -Path $NewCfg -Destination $CfgPath -Force
    Write-Host "Конфиг обновлён успешно!" -ForegroundColor Green
    return $true
}

function vpn {
    param(
        [Parameter(Position = 0)][string]$Action = "status",
        [Parameter(Position = 1)][string]$Arg = ""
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
            if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                Write-Host "mihomo уже запущен"
                return
            }
            Start-Process -FilePath $MihomoBin -ArgumentList "-d `"$MihomoDir`"" -Verb RunAs -WindowStyle Hidden
            Write-Host "VPN ON (mihomo TUN)"
        }
        "off" {
            try {
                Get-Process -Name mihomo -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction Stop
            } catch {
                Start-Process -FilePath "taskkill" -ArgumentList "/F /IM mihomo.exe" -Verb RunAs -WindowStyle Hidden -Wait
            }
            Write-Host "VPN OFF"
        }
        "add" {
            if (-not $Arg) {
                Write-Host "Использование: vpn add <ссылка_на_подписку>"
                return
            }
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin -NewUrl $Arg
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                $body = (@{ path = $CfgPath } | ConvertTo-Json -Compress)
                Invoke-RestMethod -Method Put -Uri "http://127.0.0.1:9090/configs?force=true" -Body $body -ContentType "application/json" | Out-Null
                Write-Host "mihomo перезагружен с новым конфигом"
            } elseif ($ok) {
                Write-Host "Подписка добавлена. Запустите VPN: vpn on"
            }
        }
        "update" {
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                $body = (@{ path = $CfgPath } | ConvertTo-Json -Compress)
                Invoke-RestMethod -Method Put -Uri "http://127.0.0.1:9090/configs?force=true" -Body $body -ContentType "application/json" | Out-Null
                Write-Host "mihomo перезагружен с новым конфигом"
            }
        }
        "ui" {
            Start-Process "http://127.0.0.1:9090/ui"
        }
        default {
            $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
            if (-not $proc) {
                Write-Host "mihomo: stopped"
                return
            }
            $ramMb = [math]::Round($proc.WorkingSet64 / 1MB, 1)
            Write-Host ("PID {0} | RAM {1} MB" -f $proc.Id, $ramMb)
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
    }
}

# mihomo-lite: subscription download, format detection, and config generation

function Update-MihomoConfig {
    param(
        [string]$MihomoDir,
        [string]$MihomoBin,
        [string]$NewUrl = "",
        [string]$NewPreset = "",
        [int]$TimeoutSec = 20
    )

    $lock = $null
    $workDir = Join-Path $MihomoDir (".update-" + [guid]::NewGuid().ToString("N"))
    try {
        New-Item -ItemType Directory -Force -Path $MihomoDir -ErrorAction Stop | Out-Null
        $lockPath = Join-Path $MihomoDir ".update.lock"
        $lock = [System.IO.File]::Open($lockPath, "OpenOrCreate", "ReadWrite", "None")
        New-Item -ItemType Directory -Path $workDir -ErrorAction Stop | Out-Null
        return Write-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin -WorkDir $workDir -NewUrl $NewUrl -NewPreset $NewPreset -TimeoutSec $TimeoutSec
    } catch {
        Write-Host "Ошибка обновления: $_" -ForegroundColor Red
        return $false
    } finally {
        if ($lock) {
            if (-not (Test-Path -LiteralPath (Join-Path $workDir "restore-needed"))) {
                Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
            }
            $lock.Dispose()
        }
    }
}

function Write-MihomoConfig {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$WorkDir, [string]$NewUrl, [string]$NewPreset, [int]$TimeoutSec = 20)
    $UrlFile   = Join-Path $MihomoDir "subscription.url"
    $CfgPath   = Join-Path $MihomoDir "config.yaml"
    $NewCfg    = Join-Path $WorkDir "config.yaml"
    $BakCfg    = Join-Path $MihomoDir "config.yaml.bak"
    $Preset    = if ($NewPreset) { $NewPreset } else { Get-VpnPreset -MihomoDir $MihomoDir }
    $SavedMode = Get-VpnMode -MihomoDir $MihomoDir
    $utf8      = [System.Text.UTF8Encoding]::new($false)

    $Url = ""
    if ($NewUrl) {
        $Url = $NewUrl
    } else {
        if (-not (Test-Path $UrlFile)) {
            Write-Host "Не найден файл со ссылкой: $UrlFile" -ForegroundColor Red
            Write-Host "Добавьте подписку командой: vpn add <URL>"
            return $false
        }
        $Url = [System.IO.File]::ReadAllText($UrlFile).TrimEnd([char[]]"`r`n")
    }
    if ($Url -notmatch '^https?://' -or $Url -match '[\r\n]') {
        Write-Host "Ошибка: укажите корректную однострочную ссылку http:// или https://" -ForegroundColor Red
        return $false
    }

    $ApiSecret = Ensure-VpnSecret -MihomoDir $MihomoDir

    $Hwid = ""
    try {
        $Hwid = (Get-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Cryptography" -Name "MachineGuid" -ErrorAction Stop).MachineGuid
    } catch {}

    Write-Host "Скачиваю свежую подписку (пресет: $Preset)..."
    $RawFile = Join-Path $WorkDir "raw.tmp"
    $text = ""
    $curlOut = ""
    $uaList = @(
        @{ ua = "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/windows"; hwid = $true },
        @{ ua = "clash-verge/v2.0.0"; hwid = $false },
        @{ ua = "mihomo/1.19.35"; hwid = $false },
        @{ ua = "Happ/2.0"; hwid = $false },
        @{ ua = "v2rayN/6.60"; hwid = $false },
        @{ ua = "HiddifyNext/2.0.5"; hwid = $false }
    )
    $escapedUrl = $Url.Replace('\', '\\').Replace('"', '\"')
    $curlCfgLine = "url = `"$escapedUrl`""
    $connectTimeout = [Math]::Min($TimeoutSec, 5)
    foreach ($entry in $uaList) {
        if (Test-Path $RawFile) { Remove-Item $RawFile -Force }
        $curlArgs = @("-q", "-fsSL", "-K", "-", "--proto", "=http,https", "--proto-redir", "=http,https", "-A", $entry.ua, "--connect-timeout", "$connectTimeout", "--max-time", "$TimeoutSec", "-o", $RawFile)
        if ($entry.hwid) {
            $curlArgs += @("-H", "x-hwid: $Hwid", "-H", "x-device-os: Windows", "-H", "x-ver-os: $([System.Environment]::OSVersion.Version.ToString())", "-H", "x-device-model: PC")
        }
        $curlOut = $curlCfgLine | & curl.exe @curlArgs 2>&1
        $curlRc = $LASTEXITCODE
        if ($curlRc -eq 0 -and (Test-Path $RawFile)) {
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
        } elseif ($curlRc -in @(6, 7, 28)) {
            break
        }
    }
    if (Test-Path $RawFile) { Remove-Item $RawFile -Force }

    if (-not $text) {
        Write-Host "Ошибка скачивания: $curlOut" -ForegroundColor Red
        return $false
    }

    $pending = @()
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
            Write-Host "Ошибка: сервер вернул неизвестный формат (не Clash YAML и не V2Ray/base64)." -ForegroundColor Red
            return $false
        }

        Write-Host "Обнаружена V2Ray/base64 подписка — собираю конфиг (пресет: $Preset)..." -ForegroundColor Cyan
        $SubFile = Join-Path $WorkDir "sub.txt"
        [System.IO.File]::WriteAllText($SubFile, $text.Trim() + "`n", $utf8)
        $pending += "sub.txt"
        $presetBlock = if ($Preset -eq "custom") { Get-VpnPresetCustomYaml } else { Get-VpnPresetSmartRuYaml }
        $text = @"
mixed-port: 7890
allow-lan: false
mode: $SavedMode
log-level: error
ipv6: false
find-process-mode: off
geodata-loader: memconservative
external-controller: 127.0.0.1:9090
secret: "$ApiSecret"
external-controller-cors:
  allow-origins:
    - "http://127.0.0.1:9090"
    - "http://localhost:9090"
  allow-private-network: false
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
  default-nameserver:
    - 77.88.8.8
    - 1.1.1.1
  nameserver:
    - https://cloudflare-dns.com/dns-query
    - 1.1.1.1
    - 8.8.8.8
  nameserver-policy:
    '+.ru': 77.88.8.8
    '+.su': 77.88.8.8
    '+.xn--p1ai': 77.88.8.8
  fake-ip-filter:
    - "*.lan"
    - "*.local"
    - "*.localhost"
    - "*.home.arpa"
    - "time.*.com"
    - "time.*.gov"
    - "ntp.*.com"
    - "*.msftconnecttest.com"
    - "*.msftncsi.com"
    - "localhost.ptlogin2.qq.com"
    - "+.stun.*.*"
    - "+.stun.*.*.*"
    - "+.srv.nintendo.net"
    - "+.stun.playstation.net"
    - "xbox.*.microsoft.com"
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
$presetBlock
"@
    } else {
        $rawLines = $text -split "`r?`n"
        $kept = New-Object System.Collections.Generic.List[string]
        $skip = $false
        $documentStarted = $false
        $documentEnded = $false
        $stripRules = ($Preset -in @("smart-ru", "custom"))
        foreach ($ln in $rawLines) {
            if ($ln -match '^---([ \t]+#.*|[ \t]*)$' -and -not $documentStarted -and -not $documentEnded) {
                $documentStarted = $true
                continue
            }
            if ($ln -match '^\.\.\.([ \t]+#.*|[ \t]*)$') {
                $documentEnded = $true
                continue
            }
            if ($ln -notmatch '^[ \t]*(#|$)') {
                if ($documentEnded -or $ln -match '^(---|\.\.\.)([ \t]|$)|^%') {
                    Write-Host "Ошибка: ожидается один YAML-документ с конфигурацией Mihomo." -ForegroundColor Red
                    return $false
                }
                $documentStarted = $true
            }
            if ($ln -match "^(external-controller-cors|external-controller-unix|external-controller-pipe|external-controller-tls):") {
                $skip = $true
                continue
            }
            if ($stripRules -and $ln -match "^(proxy-groups|rule-providers|rules):") {
                $skip = $true
                continue
            }
            if ($ln -match "^[^ \t#]" -and $ln -notmatch "^-(?:[ \t]|$)") {
                $skip = $false
            }
            if (-not $skip) { $kept.Add($ln) }
        }
        $text = ($kept -join "`n") + "`n"

        $text = [regex]::Replace($text, "(?m)^unified-delay:\s*\S+", "unified-delay: false")
        $text = [regex]::Replace($text, "(?m)^log-level:\s*\S+", "log-level: error")
        $text = [regex]::Replace($text, "(?m)^tcp-concurrent:\s*\S+", "tcp-concurrent: false")

        foreach ($k in @("external-ui", "external-ui-url", "find-process-mode", "geodata-loader", "secret", "mode")) {
            $text = [regex]::Replace($text, "(?m)^${k}:.*\r?\n?", "")
        }

        $extraLines = @(
            "secret: `"$ApiSecret`"",
            'external-controller-unix: ""',
            'external-controller-pipe: ""',
            'external-controller-tls: ""',
            "external-controller-cors:",
            "  allow-origins:",
            '    - "http://127.0.0.1:9090"',
            '    - "http://localhost:9090"',
            "  allow-private-network: false",
            "external-ui: ui",
            'external-ui-url: "https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip"',
            "find-process-mode: off",
            "geodata-loader: memconservative",
            "mode: $SavedMode"
        )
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
            $text = [regex]::Replace($text, "(?m)^external-controller:[^\r\n]*", "external-controller: 127.0.0.1:9090`n$extra")
        } else {
            $text = "external-controller: 127.0.0.1:9090`n$extra`n$text"
        }

        # Preserve provider settings while overriding the flags below.
        $tunKey = '(?m)^(?:"tun"|''tun''|tun)[ \t]*:'
        if ($text -match $tunKey) {
            $text = [regex]::Replace($text, $tunKey, "x-mihomo-lite-subscription-tun: &mihomo_lite_subscription_tun")
            $text += "`ntun:`n  <<: *mihomo_lite_subscription_tun`n  enable: true`n  auto-route: true`n"
        } else {
            $text += "`ntun:`n  enable: true`n  auto-route: true`n  auto-detect-interface: true`n"
        }
        $text = [regex]::Replace($text, "(?m)(^sniffer:\r?\n\s+enable:\s*)\S+", "`${1}true", 1)

        if ($Preset -eq "smart-ru") {
            $text += "`n" + (Get-VpnPresetSmartRuYaml) + "`n"
        } elseif ($Preset -eq "custom") {
            $text += "`n" + (Get-VpnPresetCustomYaml) + "`n"
        } else {
            if ($text -notmatch "DOMAIN-SUFFIX,ru,") {
                $ruTarget = if ($text -match "name:\s*Российские сайты") { "Российские сайты" } else { "DIRECT" }
                $ruRules = "  - DOMAIN-SUFFIX,ru,$ruTarget`n  - DOMAIN-SUFFIX,su,$ruTarget`n  - DOMAIN-SUFFIX,xn--p1ai,$ruTarget`n"
                $text = [regex]::Replace($text, "(?m)^(\s+-\s+MATCH,)", "$ruRules`$1", 1)
            }
        }
    }

    $CustomRulesFile = Join-Path $MihomoDir "custom-rules.txt"
    if (Test-Path $CustomRulesFile) {
        $customLines = @([System.IO.File]::ReadAllLines($CustomRulesFile, $utf8) | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith("#") })
        if ($customLines.Count -gt 0) {
            $formatted = ($customLines | ForEach-Object {
                if ($_.StartsWith("- ")) { "  $_" } else { "  - $_" }
            }) -join "`n"
            $text = [regex]::Replace($text, "(?m)^(rules:\s*\r?\n)", "`$1$formatted`n", 1)
        }
    }

    [System.IO.File]::WriteAllText($NewCfg, $text, $utf8)
    $testCfg = $NewCfg
    if ($pending -contains "sub.txt") {
        $testCfg = Join-Path $WorkDir "validate.yaml"
        $testText = $text.Replace("    path: ./sub.txt", "    path: ./$([System.IO.Path]::GetFileName($WorkDir))/sub.txt")
        [System.IO.File]::WriteAllText($testCfg, $testText, $utf8)
    }

    Write-Host "Проверяю конфиг через mihomo -t..."
    $testOut = & $MihomoBin -t -f $testCfg -d $MihomoDir 2>&1
    if ($LASTEXITCODE -ne 0) {
        Write-Host "Проверка не прошла! Старый конфиг и ссылка сохранены." -ForegroundColor Red
        $testOut | ForEach-Object { Write-Host $_ }
        return $false
    }

    if ($NewUrl) {
        [System.IO.File]::WriteAllText((Join-Path $WorkDir "subscription.url"), $Url + "`n", $utf8)
        $pending += "subscription.url"
    }
    if ($NewPreset) {
        [System.IO.File]::WriteAllText((Join-Path $WorkDir "preset.txt"), $NewPreset + "`n", $utf8)
        $pending += "preset.txt"
    }
    $pending += "config.yaml"
    foreach ($name in $pending) {
        $file = Join-Path $MihomoDir $name
        if (Test-Path -LiteralPath $file) {
            Copy-Item -LiteralPath $file -Destination (Join-Path $WorkDir "old.$name") -ErrorAction Stop
        }
    }
    if (Test-Path -LiteralPath $CfgPath) {
        Copy-Item -LiteralPath $CfgPath -Destination $BakCfg -Force -ErrorAction Stop
    }

    $changed = @()
    try {
        foreach ($name in $pending) {
            $changed += $name
            Move-Item -LiteralPath (Join-Path $WorkDir $name) -Destination (Join-Path $MihomoDir $name) -Force -ErrorAction Stop
        }
    } catch {
        foreach ($name in $changed) {
            $file = Join-Path $MihomoDir $name
            $backup = Join-Path $WorkDir "old.$name"
            try {
                if (Test-Path -LiteralPath $backup) {
                    Move-Item -LiteralPath $backup -Destination $file -Force -ErrorAction Stop
                } elseif (Test-Path -LiteralPath $file) {
                    Remove-Item -LiteralPath $file -Force -ErrorAction Stop
                }
            } catch {
                [System.IO.File]::WriteAllText((Join-Path $WorkDir "restore-needed"), "")
                Write-Host "Ошибка восстановления. Резервные копии сохранены в $WorkDir" -ForegroundColor Red
            }
        }
        throw
    }
    if ($NewUrl) { Write-Host "Ссылка подписки сохранена в $UrlFile" }
    Write-Host "Конфиг обновлён успешно!" -ForegroundColor Green
    return $true
}

function Update-MihomoConfigAndReload {
    param([string]$MihomoDir, [string]$MihomoBin, [string]$NewUrl = "", [string]$NewPreset = "")
    if (-not (Update-MihomoConfig @PSBoundParameters)) { return $false }
    if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
        return Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath (Join-Path $MihomoDir "config.yaml")
    }
    return $true
}

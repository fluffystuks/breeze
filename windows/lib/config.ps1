# mihomo-lite: subscription download, format detection, and config generation

function Update-MihomoConfig {
    param(
        [string]$MihomoDir,
        [string]$MihomoBin,
        [string]$NewUrl = ""
    )

    $UrlFile   = Join-Path $MihomoDir "subscription.url"
    $CfgPath   = Join-Path $MihomoDir "config.yaml"
    $NewCfg    = Join-Path $MihomoDir "config.yaml.new"
    $BakCfg    = Join-Path $MihomoDir "config.yaml.bak"
    $Preset    = Get-VpnPreset -MihomoDir $MihomoDir
    $SavedMode = Get-VpnMode -MihomoDir $MihomoDir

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

    $ApiSecret = Ensure-VpnSecret -MihomoDir $MihomoDir

    $Hwid = ""
    try {
        $Hwid = (Get-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Cryptography" -Name "MachineGuid" -ErrorAction Stop).MachineGuid
    } catch {}

    Write-Host "Скачиваю свежую подписку (пресет: $Preset)..."
    $RawFile = Join-Path $MihomoDir "raw.tmp"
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
    $curlCfgLine = "url = `"$Url`""
    foreach ($entry in $uaList) {
        if (Test-Path $RawFile) { Remove-Item $RawFile -Force }
        $curlArgs = @("-fsSL", "-K", "-", "-A", $entry.ua, "--max-time", "20", "-o", $RawFile)
        if ($entry.hwid) {
            $curlArgs += @("-H", "x-hwid: $Hwid", "-H", "x-device-os: Windows", "-H", "x-ver-os: $([System.Environment]::OSVersion.Version.ToString())", "-H", "x-device-model: PC")
        }
        $curlOut = $curlCfgLine | & curl.exe @curlArgs 2>&1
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

        Write-Host "Обнаружена V2Ray/base64 подписка — собираю конфиг (пресет: $Preset)..." -ForegroundColor Cyan
        $SubFile = Join-Path $MihomoDir "sub.txt"
        [System.IO.File]::WriteAllText($SubFile, $text.Trim() + "`n", [System.Text.UTF8Encoding]::new($false))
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
        $stripRules = ($Preset -in @("smart-ru", "custom"))
        foreach ($ln in $rawLines) {
            if ($ln -match "^external-controller-cors:") {
                $skip = $true
                continue
            }
            if ($stripRules -and $ln -match "^(proxy-groups|rule-providers|rules):") {
                $skip = $true
                continue
            }
            if ($ln -match "^[^ \t#]") {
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
            $text = [regex]::Replace($text, "(?m)^external-controller:\s*.*$", "external-controller: 127.0.0.1:9090`n$extra", 1)
        } else {
            $text = "external-controller: 127.0.0.1:9090`n$extra`n$text"
        }

        $text = [regex]::Replace($text, "(?m)(^tun:\r?\n\s+enable:\s*)\S+", "`${1}true", 1)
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

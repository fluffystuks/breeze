# Lightweight mihomo VPN (TUN mode) for Windows PowerShell (zero external dependencies)
$script:VpnScriptPath = $PSCommandPath

function Get-VpnSecret {
    param([string]$MihomoDir)
    $sf = Join-Path $MihomoDir "api.secret"
    if (Test-Path $sf) {
        $v = (Get-Content -Path $sf -Raw).Trim()
        if ($v) { return $v }
    }
    $cfg = Join-Path $MihomoDir "config.yaml"
    if (Test-Path $cfg) {
        $m = [regex]::Match([System.IO.File]::ReadAllText($cfg), '(?m)^secret:\s*"([^"]+)"')
        if ($m.Success) { return $m.Groups[1].Value }
    }
    return ""
}

function Ensure-VpnSecret {
    param([string]$MihomoDir)
    New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
    $sf = Join-Path $MihomoDir "api.secret"
    if (Test-Path $sf) {
        $v = (Get-Content -Path $sf -Raw).Trim()
        if ($v) { return $v }
    }
    $bytes = New-Object byte[] 16
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $tok = ($bytes | ForEach-Object { $_.ToString("x2") }) -join ""
    [System.IO.File]::WriteAllText($sf, $tok + "`n", [System.Text.UTF8Encoding]::new($false))
    return $tok
}

function Invoke-VpnApi {
    param(
        [string]$MihomoDir,
        [string]$Path,
        [string]$Method = "Get",
        [string]$Body = "",
        [int]$TimeoutSec = 4
    )
    $sec = Get-VpnSecret -MihomoDir $MihomoDir
    $headers = @{}
    if ($sec) { $headers["Authorization"] = "Bearer $sec" }
    $params = @{
        Method     = $Method
        Uri        = "http://127.0.0.1:9090$Path"
        Headers    = $headers
        TimeoutSec = $TimeoutSec
    }
    if ($Body) {
        $params["Body"] = $Body
        $params["ContentType"] = "application/json"
    }
    return Invoke-RestMethod @params
}

function Invoke-MihomoReload {
    param([string]$MihomoDir, [string]$CfgPath)
    $proc = Get-Process -Name mihomo -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $proc) {
        return $false
    }
    $ramMb = $proc.WorkingSet64 / 1MB

    # Full in-process /restart only when RAM > 180 MB; otherwise seamless hot-reload
    if ($ramMb -gt 180) {
        $restarted = $false
        try {
            Invoke-VpnApi -MihomoDir $MihomoDir -Path "/restart" -Method "Post" -TimeoutSec 5 | Out-Null
            $restarted = $true
        } catch {
            try {
                Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:9090/restart" -TimeoutSec 5 | Out-Null
                $restarted = $true
            } catch {}
        }
        if ($restarted) {
            Start-Sleep -Milliseconds 500
            for ($i = 0; $i -lt 6; $i++) {
                try { Invoke-VpnApi -MihomoDir $MihomoDir -Path "/version" -TimeoutSec 1 | Out-Null; break } catch { Start-Sleep -Milliseconds 400 }
            }
            Write-Host "mihomo перезагружен (память очищена)" -ForegroundColor Green
            return $true
        }
    }

    $body = (@{ path = $CfgPath } | ConvertTo-Json -Compress)
    try {
        Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs?force=true" -Method "Put" -Body $body -TimeoutSec 5 | Out-Null
        Write-Host "mihomo обновлён без разрыва соединений" -ForegroundColor Green
        return $true
    } catch {
        try {
            Invoke-RestMethod -Method Put -Uri "http://127.0.0.1:9090/configs?force=true" -Body $body -ContentType "application/json" -TimeoutSec 5 | Out-Null
            Write-Host "mihomo обновлён без разрыва соединений" -ForegroundColor Green
            return $true
        } catch {
            Write-Host "Внимание: mihomo запущен, но API (http://127.0.0.1:9090) не ответил. Выполните: vpn restart" -ForegroundColor Yellow
            return $false
        }
    }
}

function Get-VpnPresetSmartRuYaml {
    return @"
proxy-groups:
  - name: Зарубежные сайты
    type: select
    proxies:
      - ⚡ Авто (лучший пинг)
      - DIRECT
    include-all: true
  - name: ⚡ Авто (лучший пинг)
    type: url-test
    url: https://www.gstatic.com/generate_204
    interval: 300
    tolerance: 50
    lazy: true
    include-all: true
  - name: Российские сайты
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
  - name: 📺 YouTube
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
  - name: Discord
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
  - name: Telegram
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
  - name: AI
    type: select
    proxies:
      - Зарубежные сайты
      - DIRECT
    include-all: true
  - name: 🎮 Игры
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
  - name: 🧲 Торрент
    type: select
    proxies:
      - DIRECT
      - Зарубежные сайты
rule-providers:
  private-domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geosite@release/mihomo/private.mrs
    path: ./rule-sets/geosite-private.mrs
  private-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geoip@release/mihomo/private.mrs
    path: ./rule-sets/geoip-private.mrs
  torrent-trackers:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/torrent-trackers.mrs
    path: ./rule-sets/torrent-trackers.mrs
  torrent-clients:
    type: http
    behavior: classical
    format: yaml
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/torrent-clients.yaml
    path: ./rule-sets/torrent-clients.yaml
  games-direct:
    type: http
    behavior: classical
    format: yaml
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/games-direct.yaml
    path: ./rule-sets/games-direct.yaml
  games-proxy:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-games@cn.mrs
    path: ./rule-sets/games-proxy.mrs
  games-intl:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-games.mrs
    path: ./rule-sets/games-intl.mrs
  youtube:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/youtube.mrs
    path: ./rule-sets/youtube.mrs
  discord_domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/discord.mrs
    path: ./rule-sets/discord_domains.mrs
  discord_voiceips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/discord-voice-ip-list.mrs
    path: ./rule-sets/discord_voiceips.mrs
  telegram-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geoip/telegram.mrs
    path: ./rule-sets/telegram-ips.mrs
  telegram-domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/telegram.mrs
    path: ./rule-sets/telegram-domains.mrs
  ai:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-ai-!cn.mrs
    path: ./rule-sets/ai.mrs
  refilter_domains:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/re-filter/domain-rule.mrs
    path: ./rule-sets/domain-rule.mrs
  refilter_ipsum:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/re-filter/ip-rule.mrs
    path: ./rule-sets/ip-rule.mrs
  category-ru:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/MetaCubeX/meta-rules-dat@meta/geo/geosite/category-ru.mrs
    path: ./rule-sets/category-ru.mrs
  ru-apps:
    type: http
    behavior: classical
    format: yaml
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/legiz-ru/mihomo-rule-sets@main/other/ru-app-list.yaml
    path: ./rule-sets/ru-apps.yaml
  apple:
    type: http
    behavior: domain
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geosite@release/mihomo/apple.mrs
    path: ./rule-sets/apple.mrs
  direct-ips:
    type: http
    behavior: ipcidr
    format: mrs
    interval: 86400
    url: https://cdn.jsdelivr.net/gh/hydraponique/roscomvpn-geoip@release/mihomo/direct.mrs
    path: ./rule-sets/direct.mrs
rules:
  - RULE-SET,private-domains,DIRECT
  - RULE-SET,private-ips,DIRECT,no-resolve
  - IP-CIDR,17.0.0.0/8,DIRECT,no-resolve
  - OR,((DST-PORT,5223),(DOMAIN-SUFFIX,push.apple.com)),DIRECT
  - OR,((DST-PORT,5228-5230),(DOMAIN-KEYWORD,mtalk),(DOMAIN-SUFFIX,fcm.googleapis.com)),DIRECT
  - PROCESS-NAME-REGEX,(?i).*(tailscale|wireguard|netbird|anydesk|rustdesk|teamviewer).*,DIRECT
  - RULE-SET,youtube,📺 YouTube
  - DOMAIN-KEYWORD,youtube,📺 YouTube
  - DOMAIN-KEYWORD,googlevideo,📺 YouTube
  - DOMAIN-SUFFIX,youtu.be,📺 YouTube
  - RULE-SET,torrent-clients,🧲 Торрент
  - RULE-SET,torrent-trackers,🧲 Торрент
  - PROCESS-NAME-REGEX,(?i)(torrent|transmission|deluge|aria2|tixati|vuze|bitcomet|frostwire|tribler|libtorrent|webtorrent|bitlord|folx|ktorrent|rtorrent|qbit),🧲 Торрент
  - RULE-SET,games-direct,🎮 Игры
  - RULE-SET,games-proxy,🎮 Игры
  - RULE-SET,games-intl,🎮 Игры
  - DOMAIN-SUFFIX,roblox.com,🎮 Игры
  - DOMAIN-SUFFIX,rbxcdn.com,🎮 Игры
  - DOMAIN-SUFFIX,ea.com,🎮 Игры
  - DOMAIN-SUFFIX,origin.com,🎮 Игры
  - PROCESS-NAME-REGEX,(?i).*(steam|epicgames|battlenet|riot|valorant|leagueoflegends).*,🎮 Игры
  - AND,((NETWORK,udp),(DST-PORT,19200-19500)),Discord
  - AND,((RULE-SET,discord_voiceips),(NETWORK,udp),(DST-PORT,50000-50100)),Discord
  - RULE-SET,discord_domains,Discord
  - PROCESS-NAME-REGEX,(?i).*discord.*,Discord
  - RULE-SET,telegram-ips,Telegram
  - RULE-SET,telegram-domains,Telegram
  - PROCESS-NAME-REGEX,(?i).*(telegram|ayugram).*,Telegram
  - DOMAIN-SUFFIX,gemini.google.com,AI
  - DOMAIN-SUFFIX,gemini.google,AI
  - RULE-SET,ai,AI
  - RULE-SET,refilter_domains,Зарубежные сайты
  - RULE-SET,refilter_ipsum,Зарубежные сайты,no-resolve
  - DOMAIN-SUFFIX,ru,Российские сайты
  - DOMAIN-SUFFIX,su,Российские сайты
  - DOMAIN-SUFFIX,xn--p1ai,Российские сайты
  - RULE-SET,category-ru,Российские сайты
  - RULE-SET,ru-apps,Российские сайты
  - RULE-SET,apple,Российские сайты
  - RULE-SET,direct-ips,Российские сайты,no-resolve
  - MATCH,Зарубежные сайты
"@
}

function Get-VpnPresetCustomYaml {
    return @"
proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - ⚡ Авто (лучший пинг)
      - DIRECT
    include-all: true
  - name: ⚡ Авто (лучший пинг)
    type: url-test
    url: https://www.gstatic.com/generate_204
    interval: 300
    tolerance: 50
    lazy: true
    include-all: true
rules:
  - IP-CIDR,127.0.0.0/8,DIRECT,no-resolve
  - IP-CIDR,10.0.0.0/8,DIRECT,no-resolve
  - IP-CIDR,172.16.0.0/12,DIRECT,no-resolve
  - IP-CIDR,192.168.0.0/16,DIRECT,no-resolve
  - OR,((DST-PORT,5223),(DOMAIN-SUFFIX,push.apple.com)),DIRECT
  - OR,((DST-PORT,5228-5230),(DOMAIN-KEYWORD,mtalk),(DOMAIN-SUFFIX,fcm.googleapis.com)),DIRECT
  - MATCH,PROXY
"@
}

function Get-VpnPreset {
    param([string]$MihomoDir)
    $pf = Join-Path $MihomoDir "preset.txt"
    if (Test-Path $pf) {
        $v = (Get-Content -Path $pf -Raw).Trim()
        if ($v) { return $v }
    }
    return "provider"
}

function Set-VpnPreset {
    param([string]$MihomoDir, [string]$Preset)
    New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
    $pf = Join-Path $MihomoDir "preset.txt"
    [System.IO.File]::WriteAllText($pf, $Preset + "`n", [System.Text.UTF8Encoding]::new($false))
}

function Get-VpnMode {
    param([string]$MihomoDir)
    $mf = Join-Path $MihomoDir "mode.txt"
    if (Test-Path $mf) {
        $v = (Get-Content -Path $mf -Raw).Trim().ToLower()
        if ($v -in @("rule", "global", "direct")) { return $v }
    }
    return "rule"
}

function Set-VpnMode {
    param([string]$MihomoDir, [string]$Mode)
    New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
    $mf = Join-Path $MihomoDir "mode.txt"
    [System.IO.File]::WriteAllText($mf, $Mode + "`n", [System.Text.UTF8Encoding]::new($false))
}

function Resolve-VpnRule {
    param(
        [string]$MihomoDir,
        [string]$Arg1,
        [string]$Arg2 = ""
    )
    if ($Arg1 -match "[\r\n]" -or $Arg2 -match "[\r\n]") { return $null }
    $Arg1 = $Arg1.Trim()
    $Arg2 = $Arg2.Trim()

    if (-not $Arg2) {
        if ($Arg1 -match "^(DOMAIN|DOMAIN-SUFFIX|DOMAIN-KEYWORD|DOMAIN-REGEX|IP-CIDR|IP-CIDR6|SRC-IP-CIDR|GEOIP|GEOSITE|PROCESS-NAME|PROCESS-NAME-REGEX|DST-PORT|SRC-PORT|RULE-SET|MATCH|AND|OR|NOT),[^;#]+$") {
            return $Arg1
        }
        return $null
    }

    $cfgPath = Join-Path $MihomoDir "config.yaml"
    $cfgText = if (Test-Path $cfgPath) { [System.IO.File]::ReadAllText($cfgPath, [System.Text.UTF8Encoding]::new($false)) } else { "" }
    $mainGroup = if ($cfgText -match "name:\s*Зарубежные сайты") { "Зарубежные сайты" } else { "PROXY" }

    $target = switch ($Arg1.ToLower()) {
        { $_ -in @("direct", "dir", "ru") }    { "DIRECT" }
        { $_ -in @("vpn", "proxy") }           { $mainGroup }
        { $_ -in @("block", "reject", "ads") } { "REJECT" }
        { $_ -in @("youtube", "yt") }          { if ($cfgText -match "name:\s*📺 YouTube") { "📺 YouTube" } else { $mainGroup } }
        { $_ -in @("discord", "ds") }          { if ($cfgText -match "name:\s*Discord") { "Discord" } else { $mainGroup } }
        { $_ -in @("telegram", "tg") }         { if ($cfgText -match "name:\s*Telegram") { "Telegram" } else { $mainGroup } }
        "ai"                                   { if ($cfgText -match "name:\s*AI") { "AI" } else { $mainGroup } }
        { $_ -in @("games", "game") }          { if ($cfgText -match "name:\s*🎮 Игры") { "🎮 Игры" } else { $mainGroup } }
        "torrent"                              { if ($cfgText -match "name:\s*🧲 Торрент") { "🧲 Торрент" } else { "DIRECT" } }
        default {
            if ($Arg1 -match "[,;#]") { return $null }
            $Arg1
        }
    }

    $val = $Arg2
    if ($val -notmatch "^\d{1,3}(\.\d{1,3}){3}/\d{1,2}$") {
        $val = $val -replace "^https?://", ""
        $val = ($val -split "/")[0]
        $val = ($val -split ":")[0]
        $val = $val.TrimStart(".")
    }

    # Convert IDN (e.g. .рф) to Punycode
    if ($val -match "[^\x00-\x7F]") {
        try {
            $idn = New-Object System.Globalization.IdnMapping
            $val = $idn.GetAscii($val)
        } catch { return $null }
    }

    # Strict IPv4 / CIDR validation
    if ($val -match "^(\d{1,3}(?:\.\d{1,3}){3})(?:/(\d{1,2}))?$") {
        $ipPart = $Matches[1]
        $prefix = if ($Matches[2]) { [int]$Matches[2] } else { 32 }
        $parsedIp = $null
        if (-not [System.Net.IPAddress]::TryParse($ipPart, [ref]$parsedIp) -or $parsedIp.AddressFamily -ne [System.Net.Sockets.AddressFamily]::InterNetwork -or $prefix -lt 0 -or $prefix -gt 32) {
            return $null
        }
        return "IP-CIDR,$ipPart/$prefix,$target,no-resolve"
    }

    # Strict domain validation
    if ($val -like "*.*") {
        if ($val -match "^([a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?\.)+[a-zA-Z0-9-]{2,63}$") {
            return "DOMAIN-SUFFIX,$val,$target"
        }
        return $null
    }

    # Strict keyword validation
    if ($val -match "^[a-zA-Z0-9_-]{2,64}$") {
        return "DOMAIN-KEYWORD,$val,$target"
    }
    return $null
}

function Resolve-VpnGroupName {
    param($Proxies, [string]$Requested = "")
    $aliases = @{
        "yt" = "📺 YouTube"; "youtube" = "📺 YouTube"
        "ds" = "Discord"; "discord" = "Discord"
        "tg" = "Telegram"; "telegram" = "Telegram"
        "ai" = "AI"; "games" = "🎮 Игры"; "game" = "🎮 Игры"
        "ru" = "Российские сайты"; "torrent" = "🧲 Торрент"
    }
    $g = if ($Requested) {
        $lk = $Requested.ToLower()
        if ($aliases.ContainsKey($lk)) { $aliases[$lk] } else { $Requested }
    } else { "" }

    if ($g -and $Proxies.PSObject.Properties[$g]) { return $g }
    if ($Proxies.PSObject.Properties["Зарубежные сайты"]) { return "Зарубежные сайты" }
    if ($Proxies.PSObject.Properties["PROXY"]) { return "PROXY" }
    foreach ($p in $Proxies.PSObject.Properties) {
        if ($p.Value.type -eq "Selector" -and $p.Name -ne "GLOBAL" -and $p.Value.all) {
            return $p.Name
        }
    }
    return "GLOBAL"
}

function Show-VpnHelp {
    @"
Использование: vpn <команда>

Основные команды:
  on                          Запустить VPN (mihomo TUN)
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
  upgrade                              Обновить бинарник ядра mihomo.exe
  uninstall                            Полное удаление задач, конфигов и профиля
  help                                 Показать эту справку
"@ | Write-Host
}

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
                    Invoke-VpnApi -MihomoDir $MihomoDir -Path "/version" -TimeoutSec 1 | Out-Null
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
            $presetFile = Join-Path $MihomoDir "preset.txt"
            if (-not (Test-Path $presetFile)) {
                if ([Environment]::UserInteractive -and -not [Console]::IsInputRedirected) {
                    Write-Host "Выберите пресет правил:"
                    Write-Host "  1) smart-ru  — готовый пресет (РФ напрямую, YouTube/Discord/Telegram/AI/Игры/Торрент) [по умолчанию]"
                    Write-Host "  2) custom    — пустая база под свои правила (локалка напрямую, остальное через VPN)"
                    Write-Host "  3) provider  — оставить правила из самой Clash-подписки"
                    $choice = Read-Host "Выбор [1-3, Enter = 1]"
                    switch ($choice.Trim().ToLower()) {
                        { $_ -in @("2", "custom") }   { Set-VpnPreset -MihomoDir $MihomoDir -Preset "custom" }
                        { $_ -in @("3", "provider") } { Set-VpnPreset -MihomoDir $MihomoDir -Preset "provider" }
                        default                       { Set-VpnPreset -MihomoDir $MihomoDir -Preset "smart-ru" }
                    }
                } else {
                    Set-VpnPreset -MihomoDir $MihomoDir -Preset "smart-ru"
                }
            }
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin -NewUrl $Arg
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
            } elseif ($ok) {
                Write-Host "Подписка добавлена. Запустите VPN: vpn on"
            }
        }
        "update" {
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
            if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
            } elseif ($ok) {
                Write-Host "Запустите VPN: vpn on"
            }
        }
        "preset" {
            $curP = Get-VpnPreset -MihomoDir $MihomoDir
            if (-not $Arg) {
                Write-Host "Текущий пресет: $curP"
                Write-Host "Доступные пресеты:"
                Write-Host "  smart-ru  — готовый пресет (РФ напрямую, YouTube/Discord/Telegram/AI/Игры/Торрент)"
                Write-Host "  custom    — пустая база под свои правила (локалка напрямую, остальное через VPN)"
                Write-Host "  provider  — оставить правила из самой Clash-подписки"
                Write-Host "Сменить: vpn preset <smart-ru|custom|provider>"
                return
            }
            $newP = $Arg.ToLower()
            if ($newP -notin @("smart-ru", "custom", "provider")) {
                Write-Host "Неизвестный пресет: $Arg (доступно: smart-ru, custom, provider)" -ForegroundColor Red
                return
            }
            Set-VpnPreset -MihomoDir $MihomoDir -Preset $newP
            $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
            if (-not $ok) {
                Set-VpnPreset -MihomoDir $MihomoDir -Preset $curP
                Write-Host "Откат пресета обратно на: $curP" -ForegroundColor Yellow
                return
            }
            Write-Host "Пресет активирован: $newP" -ForegroundColor Green
            if ($newP -eq "custom") {
                Write-Host "Добавляйте свои правила: vpn rule add direct site.ru | vpn rule add vpn site.com"
            }
            if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
            }
        }
        "mode" {
            if (-not $Arg) {
                try {
                    $cfg = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -TimeoutSec 3
                    Write-Host "Текущий режим: $($cfg.mode)"
                } catch {
                    Write-Host "Текущий режим: $(Get-VpnMode -MihomoDir $MihomoDir) (сохранён)"
                }
                Write-Host "Переключить: vpn mode <rule|global|direct>"
                return
            }
            $m = $Arg.ToLower()
            if ($m -notin @("rule", "global", "direct")) {
                Write-Host "Неизвестный режим: $Arg (доступно: rule, global, direct)" -ForegroundColor Red
                return
            }
            Set-VpnMode -MihomoDir $MihomoDir -Mode $m
            if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                try {
                    $body = (@{ mode = $m } | ConvertTo-Json -Compress)
                    Invoke-VpnApi -MihomoDir $MihomoDir -Path "/configs" -Method "Patch" -Body $body -TimeoutSec 4 | Out-Null
                    Write-Host "Режим переключён и сохранён: $m" -ForegroundColor Green
                } catch {
                    Write-Host "Режим сохранён ($m), но API недоступен" -ForegroundColor Yellow
                }
            } else {
                Write-Host "Режим сохранён: $m (применится при запуске)" -ForegroundColor Green
            }
        }
        "ping" {
            try {
                $proxies = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies" -TimeoutSec 4).proxies
                $group = Resolve-VpnGroupName -Proxies $proxies -Requested $Arg
                $info = $proxies.$group
                $now = $info.now
                $nodes = @($info.all)
                Write-Host "Пингую группу «$group» ($($nodes.Count) серверов)..."
                $enc = [uri]::EscapeDataString($group)
                $delays = Invoke-VpnApi -MihomoDir $MihomoDir -Path "/group/$enc/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000" -TimeoutSec 10
                $rows = @()
                for ($i = 0; $i -lt $nodes.Count; $i++) {
                    $n = $nodes[$i]
                    $d = if ($delays.PSObject.Properties[$n]) { [int]$delays.$n } else { 0 }
                    $rows += [pscustomobject]@{ Sort = $(if ($d -gt 0) { $d } else { 99999 }); Idx = ($i + 1); Name = $n; Delay = $d }
                }
                $rows | Sort-Object Sort, Idx | ForEach-Object {
                    $mark = if ($_.Name -eq $now) { "*" } else { " " }
                    $dStr = if ($_.Delay -gt 0) { "{0,4} ms" -f $_.Delay } else { "timeout" }
                    Write-Host ("{0} {1,2}. {2}  {3}" -f $mark, $_.Idx, $dStr, $_.Name)
                }
            } catch {
                Write-Host "Ошибка пинга / API недоступен (http://127.0.0.1:9090)" -ForegroundColor Red
            }
        }
        "use" {
            try {
                $proxies = (Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies" -TimeoutSec 4).proxies
                $groupReq = if ($Rest.Count -gt 0) { $Rest[0] } else { "" }
                $group = Resolve-VpnGroupName -Proxies $proxies -Requested $groupReq
                $info = $proxies.$group
                $nodes = @($info.all)
                $now = $info.now
                $pick = $Arg

                if (-not $pick) {
                    Write-Host "Группа: $group"
                    for ($i = 0; $i -lt $nodes.Count; $i++) {
                        $n = $nodes[$i]
                        $mark = if ($n -eq $now) { "*" } else { " " }
                        $hist = if ($proxies.PSObject.Properties[$n] -and $proxies.$n.history) { $proxies.$n.history } else { @() }
                        $dStr = if ($hist.Count -gt 0 -and $hist[-1].delay) { "{0,4} ms" -f $hist[-1].delay } else { "      —" }
                        Write-Host ("{0} {1,2}. {2}  {3}" -f $mark, ($i + 1), $dStr, $n)
                    }
                    $pick = (Read-Host "Выберите номер или имя (Enter — отмена)").Trim()
                    if (-not $pick) { return }
                }

                $chosen = $null
                if ($pick -match "^\d+$") {
                    $idx = [int]$pick
                    if ($idx -ge 1 -and $idx -le $nodes.Count) { $chosen = $nodes[$idx - 1] }
                } else {
                    $chosen = $nodes | Where-Object { $_ -like "*$pick*" } | Select-Object -First 1
                }

                if (-not $chosen) {
                    Write-Host "Сервер не найден: $pick" -ForegroundColor Red
                    return
                }
                $enc = [uri]::EscapeDataString($group)
                $body = (@{ name = $chosen } | ConvertTo-Json -Compress)
                Invoke-VpnApi -MihomoDir $MihomoDir -Path "/proxies/$enc" -Method "Put" -Body $body -TimeoutSec 4 | Out-Null
                Write-Host "Сервер ($group) переключён на: $chosen" -ForegroundColor Green
            } catch {
                Write-Host "Ошибка переключения / API недоступен (http://127.0.0.1:9090)" -ForegroundColor Red
            }
        }
        { $_ -in @("trace", "logs") } {
            $limit = if ($Arg -match "^\d+$") { [int]$Arg } else { 20 }
            try {
                $conns = @((Invoke-VpnApi -MihomoDir $MihomoDir -Path "/connections" -TimeoutSec 4).connections)
                if ($conns.Count -eq 0) {
                    Write-Host "Активных соединений сейчас нет."
                    return
                }
                Write-Host ("{0,-36} {1,-28} {2}" -f "ХОСТ", "ПРАВИЛО", "МАРШРУТ")
                Write-Host ("-" * 92)
                $conns | Select-Object -Last $limit | ForEach-Object {
                    $m = $_.metadata
                    $h = if ($m.host) { $m.host } elseif ($m.sniffHost) { $m.sniffHost } else { $m.destinationIP }
                    $hp = if ($m.destinationPort) { "${h}:$($m.destinationPort)" } else { "$h" }
                    $rStr = if ($_.rulePayload) { "$($_.rule)($($_.rulePayload))" } else { "$($_.rule)" }
                    $chain = ($_.chains -join " <- ")
                    if ($hp.Length -gt 35) { $hp = $hp.Substring(0, 35) }
                    if ($rStr.Length -gt 27) { $rStr = $rStr.Substring(0, 27) }
                    Write-Host ("{0,-36} {1,-28} {2}" -f $hp, $rStr, $chain)
                }
            } catch {
                Write-Host "API 127.0.0.1:9090 недоступен" -ForegroundColor Red
            }
        }
        "doctor" {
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
                $tunState = if ($cfg.tun.enable) { "включён" } else { "выключен" }
                $sniffState = if ($cfg.sniffing) { "включён" } else { "выключен" }
                Write-Host "[OK] TUN: $tunState | Sniffer: $sniffState | Режим: $($cfg.mode)" -ForegroundColor Green
            } catch {
                Write-Host "[FAIL] API 127.0.0.1:9090 недоступен (или неверный api.secret)" -ForegroundColor Red
            }
            & curl.exe -fsSI --max-time 4 "https://ya.ru" *> $null
            if ($LASTEXITCODE -eq 0) { Write-Host "[OK] Доступ к РФ-сайтам (ya.ru) работает" -ForegroundColor Green } else { Write-Host "[WARN] ya.ru не ответил за 4с" -ForegroundColor Yellow }
            & curl.exe -fsSI --max-time 4 "https://www.gstatic.com/generate_204" *> $null
            if ($LASTEXITCODE -eq 0) { Write-Host "[OK] Доступ к зарубежным сайтам работает" -ForegroundColor Green } else { Write-Host "[WARN] gstatic.com не ответил за 4с" -ForegroundColor Yellow }
        }
        "ui" {
            $sec = Get-VpnSecret -MihomoDir $MihomoDir
            $uiUrl = if ($sec) { "http://127.0.0.1:9090/ui/?hostname=127.0.0.1&port=9090&secret=$sec" } else { "http://127.0.0.1:9090/ui/" }
            Start-Process $uiUrl
        }
        { $_ -in @("rule", "rules") } {
            $RulesFile = Join-Path $MihomoDir "custom-rules.txt"
            $SubCmd = if ($Arg) { $Arg.ToLower() } else { "list" }
            $RuleArg1 = if ($Rest.Count -gt 0) { $Rest[0] } else { "" }
            $RuleArg2 = if ($Rest.Count -gt 1) { $Rest[1] } else { "" }
            switch ($SubCmd) {
                "add" {
                    if (-not $RuleArg1) {
                        Write-Host "Примеры:"
                        Write-Host "  vpn rule add direct sberbank.ru"
                        Write-Host "  vpn rule add vpn chatgpt.com"
                        Write-Host "  vpn rule add block ads.example.com"
                        Write-Host '  vpn rule add "DOMAIN-SUFFIX,example.com,DIRECT"'
                        return
                    }
                    $resolved = Resolve-VpnRule -MihomoDir $MihomoDir -Arg1 $RuleArg1 -Arg2 $RuleArg2
                    if (-not $resolved) {
                        Write-Host "Ошибка: некорректный домен, IP/CIDR или формат правила." -ForegroundColor Red
                        Write-Host "Примеры: vpn rule add direct sberbank.ru | vpn rule add vpn 1.2.3.4"
                        return
                    }
                    New-Item -ItemType Directory -Force -Path $MihomoDir | Out-Null
                    $hadFile = Test-Path $RulesFile
                    $oldContent = if ($hadFile) { [System.IO.File]::ReadAllText($RulesFile) } else { "" }
                    Add-Content -Path $RulesFile -Value $resolved
                    Write-Host "Проверяю правило: $resolved"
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
                    Write-Host "Правило добавлено: $resolved" -ForegroundColor Green
                    if (Get-Process -Name mihomo -ErrorAction SilentlyContinue) {
                        Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
                    }
                }
                { $_ -in @("rm", "remove", "del") } {
                    if (-not $RuleArg1) {
                        Write-Host "Использование: vpn rule rm <номер_строки|подстрока>"
                        return
                    }
                    if (-not (Test-Path $RulesFile)) {
                        Write-Host "Кастомных правил нет ($RulesFile)"
                        return
                    }
                    $lines = @(Get-Content -Path $RulesFile)
                    $newLines = @()
                    if ($RuleArg1 -match "^\d+$") {
                        $idx = [int]$RuleArg1
                        for ($i = 0; $i -lt $lines.Count; $i++) {
                            if (($i + 1) -ne $idx) { $newLines += $lines[$i] }
                        }
                    } else {
                        $newLines = @($lines | Where-Object { $_ -notlike "*$RuleArg1*" })
                    }
                    if ($newLines.Count -eq $lines.Count) {
                        Write-Host "Совпадений не найдено: $RuleArg1" -ForegroundColor Yellow
                        return
                    }
                    [System.IO.File]::WriteAllLines($RulesFile, [string[]]$newLines, [System.Text.UTF8Encoding]::new($false))
                    Write-Host "Правило удалено" -ForegroundColor Green
                    $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
                    if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                        Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
                    }
                }
                "edit" {
                    if (-not (Test-Path $RulesFile)) { New-Item -ItemType File -Force -Path $RulesFile | Out-Null }
                    $before = [System.IO.File]::ReadAllText($RulesFile)
                    Start-Process notepad.exe $RulesFile -Wait
                    $after = [System.IO.File]::ReadAllText($RulesFile)
                    if ($before -ne $after) {
                        Write-Host "Применяю изменения из $RulesFile..."
                        $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
                        if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                            Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
                        }
                    }
                }
                "apply" {
                    $ok = Update-MihomoConfig -MihomoDir $MihomoDir -MihomoBin $MihomoBin
                    if ($ok -and (Get-Process -Name mihomo -ErrorAction SilentlyContinue)) {
                        Invoke-MihomoReload -MihomoDir $MihomoDir -CfgPath $CfgPath | Out-Null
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
            $curP = Get-VpnPreset -MihomoDir $MihomoDir
            Write-Host ("PID {0} | CPU {1}s | RAM {2} MB" -f $proc.Id, $cpuSec, $ramMb)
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
        }
        "autostart" {
            $sub = if ($Arg) { $Arg.ToLower() } else { "status" }
            $taskName = "mihomo-lite-autostart"
            switch ($sub) {
                "on" {
                    $cmd = "schtasks /Create /TN `"$taskName`" /TR `"`"$MihomoBin`" -d `"$MihomoDir`"`" /SC ONLOGON /RL HIGHEST /F"
                    Start-Process -FilePath "cmd.exe" -ArgumentList "/c $cmd" -Verb RunAs -WindowStyle Hidden -Wait
                    Write-Host "Автозапуск VPN включён (Task Scheduler: $taskName)" -ForegroundColor Green
                }
                "off" {
                    Start-Process -FilePath "schtasks.exe" -ArgumentList "/Delete /TN `"$taskName`" /F" -Verb RunAs -WindowStyle Hidden -Wait
                    Write-Host "Автозапуск VPN выключен"
                }
                "status" {
                    & schtasks.exe /Query /TN $taskName *> $null
                    if ($LASTEXITCODE -eq 0) { Write-Host "Автозапуск VPN: включён" -ForegroundColor Green } else { Write-Host "Автозапуск VPN: выключен" }
                }
                default { Write-Host "Использование: vpn autostart <on|off|status>" -ForegroundColor Red }
            }
        }
        "autoupdate" {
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
                    $escCfg = $CfgPath.Replace("'", "''")
                    $runnerCode = @"
. '$escSp'
`$ok = Update-MihomoConfig -MihomoDir '$escDir' -MihomoBin '$escBin'
`$ts = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
if (`$ok) {
    Add-Content -Path '$escLog' -Value "[OK] `$ts"
    Invoke-MihomoReload -MihomoDir '$escDir' -CfgPath '$escCfg' | Out-Null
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
        "upgrade" {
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
            if ($wasRunning) { vpn off; Start-Sleep -Milliseconds 500 }
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $MihomoBin) | Out-Null
            Move-Item -Path $exeFile.FullName -Destination $MihomoBin -Force
            Remove-Item $tmpZip, $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
            Write-Host "mihomo обновлён до $tag" -ForegroundColor Green
            if ($wasRunning) { vpn on }
        }
        "uninstall" {
            $ans = Read-Host "Удалить mihomo-lite (задачи, конфиги в $MihomoDir и строку из `$PROFILE)? [y/N]"
            if ($ans -notin @("y", "Y", "yes", "YES")) {
                Write-Host "Отменено."
                return
            }
            vpn off
            Start-Process -FilePath "schtasks.exe" -ArgumentList "/Delete /TN `"mihomo-lite-autostart`" /F" -Verb RunAs -WindowStyle Hidden -Wait -ErrorAction SilentlyContinue
            & schtasks.exe /Delete /TN "mihomo-lite-autoupdate" /F *> $null
            if (Test-Path $MihomoDir) {
                Remove-Item -Path $MihomoDir -Recurse -Force -ErrorAction SilentlyContinue
            }
            if (Test-Path $PROFILE) {
                $pLines = @(Get-Content -Path $PROFILE | Where-Object { $_ -notlike "*mihomo-lite*vpn.ps1*" })
                [System.IO.File]::WriteAllLines($PROFILE, [string[]]$pLines, [System.Text.UTF8Encoding]::new($true))
                Write-Host "Удалена строка подключения из $PROFILE"
            }
            Write-Host "mihomo-lite удалён." -ForegroundColor Green
        }
        default {
            Write-Host "Неизвестная команда: $Action" -ForegroundColor Red
            Show-VpnHelp
        }
    }
}

Register-ArgumentCompleter -CommandName vpn -ParameterName Action -ScriptBlock {
    param($cmd, $param, $wordToComplete)
    @("on","off","restart","status","add","update","ui","ping","use","mode","trace","doctor","preset","rule","autostart","autoupdate","upgrade","uninstall","help") |
        Where-Object { $_ -like "$wordToComplete*" } |
        ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
}
Register-ArgumentCompleter -CommandName vpn -ParameterName Arg -ScriptBlock {
    param($cmd, $param, $wordToComplete, $ast, $fakeBound)
    $list = switch ($fakeBound["Action"]) {
        "preset"     { @("smart-ru","custom","provider") }
        "mode"       { @("rule","global","direct") }
        "rule"       { @("list","add","rm","edit","apply") }
        "rules"      { @("list","add","rm","edit","apply") }
        "autostart"  { @("on","off","status") }
        "autoupdate" { @("on","off","status") }
        default      { @() }
    }
    $list | Where-Object { $_ -like "$wordToComplete*" } |
        ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
}

# mihomo-lite: rule presets (smart-ru, custom) and state helpers

_vpn_preset_smart_ru_yaml() {
  cat <<'EOF'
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
EOF
}

_vpn_preset_custom_yaml() {
  cat <<'EOF'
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
EOF
}

_vpn_get_preset() {
  local cfg_dir="$1"
  local pf="$cfg_dir/preset.txt"
  if [ -s "$pf" ]; then
    tr -d ' \t\r\n' < "$pf"
  else
    echo "provider"
  fi
}

_vpn_save_preset() {
  local cfg_dir="$1"
  local preset="$2"
  local os
  os="$(uname -s)"
  if [ "$os" = "Linux" ]; then
    printf '%s\n' "$preset" | sudo tee "$cfg_dir/preset.txt" >/dev/null
    sudo chmod 644 "$cfg_dir/preset.txt"
  else
    mkdir -p "$cfg_dir"
    printf '%s\n' "$preset" > "$cfg_dir/preset.txt"
  fi
}

_vpn_get_mode() {
  local cfg_dir="$1"
  local mf="$cfg_dir/mode.txt"
  if [ -s "$mf" ]; then
    local m
    m="$(tr -d ' \t\r\n' < "$mf")"
    case "$m" in
      rule|global|direct) echo "$m"; return 0 ;;
    esac
  fi
  echo "rule"
}

_vpn_save_mode() {
  local cfg_dir="$1"
  local mode="$2"
  local os
  os="$(uname -s)"
  if [ "$os" = "Linux" ]; then
    printf '%s\n' "$mode" | sudo tee "$cfg_dir/mode.txt" >/dev/null || return 1
    sudo chmod 644 "$cfg_dir/mode.txt"
  else
    mkdir -p "$cfg_dir" || return 1
    printf '%s\n' "$mode" > "$cfg_dir/mode.txt"
  fi
}

_vpn_cfg_has_group() {
  local cfg_dir="$1"
  local gname="$2"
  local cfg="$cfg_dir/config.yaml"
  if [ -r "$cfg" ]; then
    grep -q "name: $gname" "$cfg" 2>/dev/null
  elif [ -f "$cfg" ]; then
    sudo grep -q "name: $gname" "$cfg" 2>/dev/null
  else
    return 1
  fi
}

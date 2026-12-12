# Lightweight mihomo VPN (TUN mode) for macOS & Linux (zsh/bash, zero external dependencies)
if [ -n "${ZSH_VERSION:-}" ]; then
  eval '_VPN_SCRIPT_PATH="${(%):-%x}"'
elif [ -n "${BASH_VERSION:-}" ]; then
  _VPN_SCRIPT_PATH="${BASH_SOURCE[0]}"
fi

_vpn_get_secret() {
  local cfg_dir="$1"
  local sf="$cfg_dir/api.secret"
  local cfg="$cfg_dir/config.yaml"
  if [ -r "$sf" ]; then
    tr -d ' \t\r\n' < "$sf"
    return 0
  fi
  if [ -r "$cfg" ]; then
    awk -F'"' '/^secret:[ \t]*"/ {print $2; exit}' "$cfg" 2>/dev/null
  fi
}

_vpn_ensure_secret() {
  local cfg_dir="$1"
  local sf="$cfg_dir/api.secret"
  local os
  os="$(uname -s)"
  if [ -r "$sf" ]; then
    local existing
    existing="$(tr -d ' \t\r\n' < "$sf")"
    if [ -n "$existing" ]; then
      printf '%s' "$existing"
      return 0
    fi
  fi
  local tok=""
  if command -v openssl >/dev/null 2>&1; then
    tok="$(openssl rand -hex 16 2>/dev/null || true)"
  fi
  if [ -z "$tok" ] && [ -r /dev/urandom ]; then
    tok="$(LC_ALL=C tr -dc 'a-f0-9' < /dev/urandom 2>/dev/null | head -c 32 || true)"
  fi
  [ -z "$tok" ] && tok="mh$(date +%s)$$"

  if [ "$os" = "Linux" ]; then
    sudo mkdir -p "$cfg_dir"
    printf '%s\n' "$tok" | sudo tee "$sf" >/dev/null
    sudo chown "$(id -un):$(id -gn)" "$sf" 2>/dev/null || true
    sudo chmod 600 "$sf"
  else
    mkdir -p "$cfg_dir"
    printf '%s\n' "$tok" > "$sf"
    chmod 600 "$sf"
  fi
  printf '%s' "$tok"
}

_vpn_curl_api() {
  local cfg_dir="$1"
  shift
  local sec
  sec="$(_vpn_get_secret "$cfg_dir")"
  if [ -n "$sec" ]; then
    printf 'header = "Authorization: Bearer %s"\n' "$sec" | curl -fsS -K - "$@"
  else
    curl -fsS "$@"
  fi
}

_vpn_reload() {
  local cfg_dir="$1"
  if ! pgrep -x mihomo >/dev/null 2>&1; then
    return 1
  fi
  local rss_kb=0
  rss_kb="$(ps -Ao rss,comm | awk '/[m]ihomo/ {print $1; exit}')"
  local sec
  sec="$(_vpn_get_secret "$cfg_dir")"

  # Only full in-process /restart when RSS > 180 MB; otherwise seamless hot-reload
  if [ "${rss_kb:-0}" -gt 184320 ]; then
    if _vpn_curl_api "$cfg_dir" --max-time 5 -X POST "http://127.0.0.1:9090/restart" >/dev/null 2>&1 || \
       curl -fsS --max-time 5 -X POST "http://127.0.0.1:9090/restart" >/dev/null 2>&1; then
      sleep 0.5
      local i=0
      while [ $i -lt 6 ]; do
        _vpn_curl_api "$cfg_dir" --max-time 1 "http://127.0.0.1:9090/version" >/dev/null 2>&1 && break
        sleep 0.4
        i=$((i + 1))
      done
      echo "mihomo перезагружен (память очищена)"
      return 0
    fi
  fi

  if _vpn_curl_api "$cfg_dir" --max-time 5 -X PUT "http://127.0.0.1:9090/configs?force=true" \
      -H "Content-Type: application/json" \
      -d "{\"path\":\"$cfg_dir/config.yaml\"}" >/dev/null 2>&1 || \
     curl -fsS --max-time 5 -X PUT "http://127.0.0.1:9090/configs?force=true" \
      -H "Content-Type: application/json" \
      -d "{\"path\":\"$cfg_dir/config.yaml\"}" >/dev/null 2>&1; then
    echo "mihomo обновлён без разрыва соединений"
    return 0
  fi

  if _vpn_curl_api "$cfg_dir" --max-time 5 -X POST "http://127.0.0.1:9090/restart" >/dev/null 2>&1; then
    echo "mihomo перезагружен"
    return 0
  fi

  echo "Внимание: mihomo запущен, но API (http://127.0.0.1:9090) не ответил. Выполните: vpn restart"
  return 1
}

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
    printf '%s\n' "$mode" | sudo tee "$cfg_dir/mode.txt" >/dev/null
    sudo chmod 644 "$cfg_dir/mode.txt"
  else
    mkdir -p "$cfg_dir"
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

_vpn_resolve_rule() {
  local cfg_dir="$1"
  # Reject any multi-line input immediately
  case "${2:-}${3:-}" in
    *$'\n'*|*$'\r'*) return 1 ;;
  esac
  local arg1="$2"
  local arg2="${3:-}"

  # Raw Clash rule (contains comma, single argument)
  if [ -z "$arg2" ]; then
    if printf '%s' "$arg1" | grep -qE '^(DOMAIN|DOMAIN-SUFFIX|DOMAIN-KEYWORD|DOMAIN-REGEX|IP-CIDR|IP-CIDR6|SRC-IP-CIDR|GEOIP|GEOSITE|PROCESS-NAME|PROCESS-NAME-REGEX|DST-PORT|SRC-PORT|RULE-SET|MATCH|AND|OR|NOT),[^;#]+$'; then
      printf '%s\n' "$arg1"
      return 0
    fi
    return 1
  fi

  local main_group="PROXY"
  if _vpn_cfg_has_group "$cfg_dir" "Зарубежные сайты"; then
    main_group="Зарубежные сайты"
  elif _vpn_cfg_has_group "$cfg_dir" "PROXY"; then
    main_group="PROXY"
  fi

  local target_lc target
  target_lc="$(printf '%s' "$arg1" | tr '[:upper:]' '[:lower:]')"
  case "$target_lc" in
    direct|dir|ru) target="DIRECT" ;;
    vpn|proxy) target="$main_group" ;;
    block|reject|ads) target="REJECT" ;;
    youtube|yt)
      if _vpn_cfg_has_group "$cfg_dir" "📺 YouTube"; then target="📺 YouTube"; else target="$main_group"; fi
      ;;
    discord|ds)
      if _vpn_cfg_has_group "$cfg_dir" "Discord"; then target="Discord"; else target="$main_group"; fi
      ;;
    telegram|tg)
      if _vpn_cfg_has_group "$cfg_dir" "Telegram"; then target="Telegram"; else target="$main_group"; fi
      ;;
    ai)
      if _vpn_cfg_has_group "$cfg_dir" "AI"; then target="AI"; else target="$main_group"; fi
      ;;
    games|game)
      if _vpn_cfg_has_group "$cfg_dir" "🎮 Игры"; then target="🎮 Игры"; else target="$main_group"; fi
      ;;
    torrent)
      if _vpn_cfg_has_group "$cfg_dir" "🧲 Торрент"; then target="🧲 Торрент"; else target="DIRECT"; fi
      ;;
    *)
      case "$arg1" in
        *,*|*\;*|*#*) return 1 ;;
        *) target="$arg1" ;;
      esac
      ;;
  esac

  # Clean URL if user pasted https://example.com/path (preserve IP/CIDR)
  local val="$arg2"
  if ! printf '%s' "$val" | grep -qE '^[0-9]{1,3}(\.[0-9]{1,3}){3}/[0-9]{1,2}$'; then
    val="${val#http://}"
    val="${val#https://}"
    val="${val%%/*}"
    val="${val%%:*}"
    val="${val#.}"
  fi

  # Convert IDN (e.g. .рф) to punycode if non-ASCII and python3 is available
  if printf '%s' "$val" | LC_ALL=C grep -q '[^ -~]' 2>/dev/null && command -v python3 >/dev/null 2>&1; then
    val="$(python3 -c 'import sys; print(sys.argv[1].encode("idna").decode("ascii"))' "$val" 2>/dev/null || printf '%s' "$val")"
  fi

  # Strict IPv4 / CIDR check (octets 0..255, prefix 0..32)
  if printf '%s' "$val" | grep -qE '^[0-9]{1,3}(\.[0-9]{1,3}){3}(/[0-9]{1,2})?$'; then
    if ! printf '%s' "$val" | awk -F'[./]' '{
      for (i=1; i<=4; i++) if ($i < 0 || $i > 255) exit 1
      if (NF == 5 && ($5 < 0 || $5 > 32)) exit 1
      exit 0
    }'; then
      return 1
    fi
    case "$val" in
      */*) printf 'IP-CIDR,%s,%s,no-resolve\n' "$val" "$target" ;;
      *)   printf 'IP-CIDR,%s/32,%s,no-resolve\n' "$val" "$target" ;;
    esac
    return 0
  fi

  # Strict domain validation (RFC-compliant labels)
  if printf '%s' "$val" | grep -q '\.'; then
    if printf '%s' "$val" | grep -qE '^([a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?\.)+[a-zA-Z0-9-]{2,63}$'; then
      printf 'DOMAIN-SUFFIX,%s,%s\n' "$val" "$target"
      return 0
    fi
    return 1
  fi

  # Strict keyword validation
  if printf '%s' "$val" | grep -qE '^[a-zA-Z0-9_-]{2,64}$'; then
    printf 'DOMAIN-KEYWORD,%s,%s\n' "$val" "$target"
    return 0
  fi

  return 1
}

_vpn_update_cfg() {
  local cfg_dir="$1"
  local new_url="${2:-}"
  local os
  os="$(uname -s)"
  local url_file="$cfg_dir/subscription.url"
  local cfg="$cfg_dir/config.yaml"
  local bak_cfg="$cfg_dir/config.yaml.bak"
  local mihomo_bin
  mihomo_bin="$(command -v mihomo 2>/dev/null || echo "/opt/homebrew/bin/mihomo")"
  local preset saved_mode api_secret
  preset="$(_vpn_get_preset "$cfg_dir")"
  saved_mode="$(_vpn_get_mode "$cfg_dir")"

  local url=""
  if [ -n "$new_url" ]; then
    case "$new_url" in
      http://*|https://*) url="$new_url" ;;
      *) echo "Ошибка: укажите корректную ссылку http:// или https://"; return 1 ;;
    esac
  else
    if [ "$os" = "Linux" ]; then
      url="$(sudo cat "$url_file" 2>/dev/null || true)"
    else
      url="$(cat "$url_file" 2>/dev/null || true)"
    fi
    if [ -z "$url" ]; then
      echo "Не найден файл со ссылкой: $url_file"
      echo "Добавьте подписку командой: vpn add <URL>"
      return 1
    fi
  fi

  api_secret="$(_vpn_ensure_secret "$cfg_dir")"

  local hwid="" dev_os="Linux" ver_os="" model="Linux"
  if [ "$os" = "Darwin" ]; then
    hwid="$(ioreg -rd1 -c IOPlatformExpertDevice 2>/dev/null | awk -F'"' '/IOPlatformUUID/ {print $4; exit}')"
    dev_os="macOS"
    ver_os="$(sw_vers -productVersion 2>/dev/null || echo "15.0")"
    model="MacBook"
  else
    hwid="$(cat /etc/machine-id 2>/dev/null || cat /var/lib/dbus/machine-id 2>/dev/null || true)"
    ver_os="$(uname -r)"
  fi

  echo "Скачиваю свежую подписку (пресет: $preset)..."
  local tmp_raw
  tmp_raw="$(mktemp /tmp/mihomo_raw.XXXXXX)"
  local ok="0"
  if printf 'url = "%s"\n' "$url" | curl -fsSL -K - \
    -A "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos" \
    -H "x-hwid: $hwid" \
    -H "x-device-os: $dev_os" \
    -H "x-ver-os: $ver_os" \
    -H "x-device-model: $model" \
    --max-time 20 \
    -o "$tmp_raw" && grep -qE '^(proxies|proxy-providers):' "$tmp_raw"; then
    ok="1"
  else
    for ua in "clash-verge/v2.0.0" "mihomo/1.19.35" "Happ/2.0" "v2rayN/6.60" "HiddifyNext/2.0.5"; do
      if printf 'url = "%s"\n' "$url" | curl -fsSL -K - -A "$ua" --max-time 20 -o "$tmp_raw"; then
        if grep -qE '^(proxies|proxy-providers):' "$tmp_raw"; then
          ok="1"
          break
        fi
        if grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' "$tmp_raw" 2>/dev/null || base64 -d < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' || base64 -D < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://'; then
          break
        fi
      fi
    done
  fi

  local tmp_new
  tmp_new="$(mktemp /tmp/mihomo_new.XXXXXX)"

  if [ "$ok" != "1" ]; then
    local is_uri="0"
    if grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' "$tmp_raw" 2>/dev/null; then
      is_uri="1"
    elif base64 -d < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' || base64 -D < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://'; then
      is_uri="1"
    fi

    if [ "$is_uri" != "1" ]; then
      echo "Ошибка: сервер не вернул ни Clash YAML, ни V2Ray/base64 подписку."
      head -c 160 "$tmp_raw" 2>/dev/null; echo ""
      rm -f "$tmp_raw" "$tmp_new"
      return 1
    fi

    echo "Обнаружена V2Ray/base64 подписка — собираю конфиг (пресет: $preset)..."
    if [ "$os" = "Linux" ]; then
      sudo install -m 600 "$tmp_raw" "$cfg_dir/sub.txt"
    else
      mkdir -p "$cfg_dir"
      cp "$tmp_raw" "$cfg_dir/sub.txt"
      chmod 600 "$cfg_dir/sub.txt"
    fi
    rm -f "$tmp_raw"
    cat > "$tmp_new" <<EOF
mixed-port: 7890
allow-lan: false
mode: $saved_mode
log-level: error
ipv6: false
find-process-mode: off
geodata-loader: memconservative
external-controller: 127.0.0.1:9090
secret: "$api_secret"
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
EOF
    if [ "$preset" = "custom" ]; then
      _vpn_preset_custom_yaml >> "$tmp_new"
    else
      _vpn_preset_smart_ru_yaml >> "$tmp_new"
    fi
  else
    local has_ec="0" has_sniffer="0" has_ru="0" has_mode="0" ru_target="DIRECT" strip_sections="0"
    grep -q '^external-controller:' "$tmp_raw" && has_ec="1"
    grep -q '^sniffer:' "$tmp_raw" && has_sniffer="1"
    grep -q '^mode:' "$tmp_raw" && has_mode="1"
    grep -q 'DOMAIN-SUFFIX,ru,' "$tmp_raw" && has_ru="1"
    grep -q 'name: Российские сайты' "$tmp_raw" && ru_target="Российские сайты"
    if [ "$preset" = "smart-ru" ] || [ "$preset" = "custom" ]; then
      strip_sections="1"
    fi

    awk -v has_ec="$has_ec" -v has_sniffer="$has_sniffer" -v has_mode="$has_mode" \
        -v has_ru="$has_ru" -v ru_target="$ru_target" -v strip_sections="$strip_sections" \
        -v api_secret="$api_secret" -v saved_mode="$saved_mode" '
      function print_extra() {
        print "secret: \"" api_secret "\""
        print "external-controller-cors:"
        print "  allow-origins:"
        print "    - \"http://127.0.0.1:9090\""
        print "    - \"http://localhost:9090\""
        print "  allow-private-network: false"
        print "external-ui: ui"
        print "external-ui-url: \"https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip\""
        print "find-process-mode: off"
        print "geodata-loader: memconservative"
        if (has_mode == "0") {
          print "mode: " saved_mode
        }
        if (has_sniffer == "0") {
          print "sniffer:"
          print "  enable: true"
          print "  override-destination: true"
          print "  sniff:"
          print "    TLS:"
          print "      ports: [443, 8443]"
          print "    HTTP:"
          print "      ports: [80, 8080-8880]"
          print "    QUIC:"
          print "      ports: [443, 8443]"
        }
      }
      BEGIN {
        if (has_ec == "0") {
          print "external-controller: 127.0.0.1:9090"
          print_extra()
        }
        in_tun = 0; in_sniffer = 0; in_skip = 0; in_cors = 0
        tun_done = 0; sniffer_done = 0; ec_done = 0; ru_done = 0
      }
      strip_sections == "1" && /^(proxy-groups|rule-providers|rules):/ {
        in_skip = 1; in_cors = 0; in_tun = 0; in_sniffer = 0; next
      }
      /^external-controller-cors:/ {
        in_cors = 1; in_skip = 0; in_tun = 0; in_sniffer = 0; next
      }
      /^[^ \t#]/ { in_skip = 0; in_cors = 0; in_tun = 0; in_sniffer = 0 }
      in_skip || in_cors { next }
      /^(external-ui|external-ui-url|find-process-mode|geodata-loader|secret):/ { next }
      /^mode:/ { print "mode: " saved_mode; next }
      /^unified-delay:/ { print "unified-delay: false"; next }
      /^log-level:/ { print "log-level: error"; next }
      /^tcp-concurrent:/ { print "tcp-concurrent: false"; next }
      /^external-controller:/ && ec_done == 0 {
        print "external-controller: 127.0.0.1:9090"
        print_extra()
        ec_done = 1
        next
      }
      /^tun:/ { in_tun = 1; print; next }
      /^sniffer:/ { in_sniffer = 1; print; next }
      in_tun && !tun_done && /^[ \t]+enable:/ {
        sub(/enable:[ \t]*[^ \t]+/, "enable: true")
        tun_done = 1
        print; next
      }
      in_sniffer && !sniffer_done && /^[ \t]+enable:/ {
        sub(/enable:[ \t]*[^ \t]+/, "enable: true")
        sniffer_done = 1
        print; next
      }
      strip_sections == "0" && has_ru == "0" && !ru_done && /^[ \t]+-[ \t]+MATCH,/ {
        print "  - DOMAIN-SUFFIX,ru," ru_target
        print "  - DOMAIN-SUFFIX,su," ru_target
        print "  - DOMAIN-SUFFIX,xn--p1ai," ru_target
        ru_done = 1
        print; next
      }
      { print }
    ' "$tmp_raw" > "$tmp_new"
    rm -f "$tmp_raw"

    if [ "$preset" = "smart-ru" ]; then
      _vpn_preset_smart_ru_yaml >> "$tmp_new"
    elif [ "$preset" = "custom" ]; then
      _vpn_preset_custom_yaml >> "$tmp_new"
    fi
  fi

  local custom_rules="$cfg_dir/custom-rules.txt"
  if [ -s "$custom_rules" ]; then
    local tmp_with_rules
    tmp_with_rules="$(mktemp /tmp/mihomo_rules.XXXXXX)"
    awk -v rf="$custom_rules" '
      /^rules:/ && !injected {
        print
        while ((getline line < rf) > 0) {
          gsub(/^[ \t]+|[ \t]+$/, "", line)
          if (line == "" || line ~ /^#/) continue
          if (line !~ /^- /) line = "- " line
          print "  " line
        }
        close(rf)
        injected = 1
        next
      }
      { print }
    ' "$tmp_new" > "$tmp_with_rules"
    mv "$tmp_with_rules" "$tmp_new"
  fi

  echo "Проверяю конфиг через mihomo -t..."
  if ! "$mihomo_bin" -t -f "$tmp_new" -d "$cfg_dir"; then
    echo "Проверка не прошла! Старый конфиг и ссылка сохранены."
    rm -f "$tmp_new"
    return 1
  fi

  if [ -n "$new_url" ]; then
    if [ "$os" = "Linux" ]; then
      printf '%s\n' "$new_url" | sudo tee "$url_file" >/dev/null
      sudo chmod 600 "$url_file"
    else
      mkdir -p "$cfg_dir"
      printf '%s\n' "$new_url" > "$url_file"
      chmod 600 "$url_file"
    fi
    echo "Ссылка подписки сохранена в $url_file"
  fi

  if [ "$os" = "Linux" ]; then
    [ -f "$cfg" ] && sudo cp "$cfg" "$bak_cfg" && sudo chmod 600 "$bak_cfg"
    sudo install -m 600 "$tmp_new" "$cfg"
    rm -f "$tmp_new"
  else
    [ -f "$cfg" ] && cp "$cfg" "$bak_cfg" && chmod 600 "$bak_cfg"
    mv "$tmp_new" "$cfg"
    chmod 600 "$cfg"
  fi
  echo "Конфиг обновлён успешно!"
}

_vpn_api_ping() {
  local cfg_dir="$1"
  local group_arg="${2:-}"
  if ! command -v python3 >/dev/null 2>&1; then
    echo "Для vpn ping требуется python3 (или используйте веб-панель: vpn ui)"
    return 1
  fi
  local sec
  sec="$(_vpn_get_secret "$cfg_dir")"
  VPN_API_SECRET="$sec" python3 - "$group_arg" <<'PY'
import os, sys, json, urllib.request, urllib.parse

base = "http://127.0.0.1:9090"
sec = os.environ.get("VPN_API_SECRET", "")
def get(path, timeout=8):
    headers = {"Authorization": f"Bearer {sec}"} if sec else {}
    req = urllib.request.Request(base + path, headers=headers)
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode())

try:
    proxies = get("/proxies", timeout=4).get("proxies", {})
except Exception as e:
    print(f"API недоступен ({base}): {e}")
    raise SystemExit(1)

aliases = {
    "yt": "📺 YouTube", "youtube": "📺 YouTube",
    "ds": "Discord", "discord": "Discord",
    "tg": "Telegram", "telegram": "Telegram",
    "ai": "AI", "games": "🎮 Игры", "game": "🎮 Игры",
    "ru": "Российские сайты", "torrent": "🧲 Торрент"
}
req = sys.argv[1].strip() if len(sys.argv) > 1 else ""
group = aliases.get(req.lower(), req) if req else ""

if not group or group not in proxies:
    if "Зарубежные сайты" in proxies:
        group = "Зарубежные сайты"
    elif "PROXY" in proxies:
        group = "PROXY"
    else:
        for name, info in proxies.items():
            if info.get("type") == "Selector" and name != "GLOBAL" and "all" in info:
                group = name
                break
        if not group:
            group = "GLOBAL"

info = proxies.get(group, {})
now = info.get("now", "")
nodes = info.get("all", [])
print(f"Пингую группу «{group}» ({len(nodes)} серверов)...")

q = urllib.parse.quote(group, safe="")
try:
    delays = get(f"/group/{q}/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000", timeout=10)
except Exception as e:
    print(f"Ошибка пинга: {e}")
    raise SystemExit(1)

rows = []
for idx, n in enumerate(nodes, 1):
    d = delays.get(n)
    rows.append((d if isinstance(d, int) and d > 0 else 99999, idx, n, d))

rows.sort(key=lambda x: (x[0], x[1]))
for _, idx, n, d in rows:
    mark = "*" if n == now else " "
    d_str = f"{d:4d} ms" if isinstance(d, int) and d > 0 else "timeout"
    print(f"{mark} {idx:2d}. {d_str}  {n}")
PY
}

_vpn_api_use() {
  local cfg_dir="$1"
  local pick="${2:-}"
  local group_arg="${3:-}"
  if ! command -v python3 >/dev/null 2>&1; then
    echo "Для vpn use требуется python3 (или используйте веб-панель: vpn ui)"
    return 1
  fi
  local sec
  sec="$(_vpn_get_secret "$cfg_dir")"
  VPN_API_SECRET="$sec" python3 - "$pick" "$group_arg" <<'PY'
import os, sys, json, urllib.request, urllib.parse

base = "http://127.0.0.1:9090"
sec = os.environ.get("VPN_API_SECRET", "")
def hdrs(extra=None):
    h = {"Authorization": f"Bearer {sec}"} if sec else {}
    if extra:
        h.update(extra)
    return h

def get(path):
    req = urllib.request.Request(base + path, headers=hdrs())
    with urllib.request.urlopen(req, timeout=4) as r:
        return json.loads(r.read().decode())

def put(path, payload):
    data = json.dumps(payload).encode()
    req = urllib.request.Request(base + path, data=data, method="PUT", headers=hdrs({"Content-Type": "application/json"}))
    with urllib.request.urlopen(req, timeout=4) as r:
        return r.status

try:
    proxies = get("/proxies").get("proxies", {})
except Exception as e:
    print(f"API недоступен ({base}): {e}")
    raise SystemExit(1)

aliases = {
    "yt": "📺 YouTube", "youtube": "📺 YouTube",
    "ds": "Discord", "discord": "Discord",
    "tg": "Telegram", "telegram": "Telegram",
    "ai": "AI", "games": "🎮 Игры", "game": "🎮 Игры",
    "ru": "Российские сайты", "torrent": "🧲 Торрент"
}
pick = sys.argv[1].strip() if len(sys.argv) > 1 else ""
req_g = sys.argv[2].strip() if len(sys.argv) > 2 else ""
group = aliases.get(req_g.lower(), req_g) if req_g else ""

if not group or group not in proxies:
    if "Зарубежные сайты" in proxies:
        group = "Зарубежные сайты"
    elif "PROXY" in proxies:
        group = "PROXY"
    else:
        for name, info in proxies.items():
            if info.get("type") == "Selector" and name != "GLOBAL" and "all" in info:
                group = name
                break
        if not group:
            group = "GLOBAL"

info = proxies.get(group, {})
nodes = info.get("all", [])
now = info.get("now", "")

if not nodes:
    print(f"В группе «{group}» нет серверов.")
    raise SystemExit(1)

if not pick:
    print(f"Группа: {group}")
    for idx, n in enumerate(nodes, 1):
        mark = "*" if n == now else " "
        hist = proxies.get(n, {}).get("history") or []
        d_str = f"{hist[-1].get('delay'):4d} ms" if hist and hist[-1].get("delay") else "      —"
        print(f"{mark} {idx:2d}. {d_str}  {n}")
    try:
        pick = input("Выберите номер или имя (Enter — отмена): ").strip()
    except EOFError:
        raise SystemExit(0)
    if not pick:
        raise SystemExit(0)

chosen = None
if pick.isdigit():
    i = int(pick)
    if 1 <= i <= len(nodes):
        chosen = nodes[i - 1]
else:
    pl = pick.lower()
    for n in nodes:
        if pl in n.lower():
            chosen = n
            break

if not chosen:
    print(f"Сервер не найден: {pick}")
    raise SystemExit(1)

q = urllib.parse.quote(group, safe="")
put(f"/proxies/{q}", {"name": chosen})
print(f"Сервер ({group}) переключён на: {chosen}")
PY
}

_vpn_api_trace() {
  local cfg_dir="$1"
  local limit="${2:-20}"
  if ! command -v python3 >/dev/null 2>&1; then
    echo "Для vpn trace требуется python3 (или используйте веб-панель: vpn ui)"
    return 1
  fi
  local sec
  sec="$(_vpn_get_secret "$cfg_dir")"
  VPN_API_SECRET="$sec" python3 - "$limit" <<'PY'
import os, sys, json, urllib.request

base = "http://127.0.0.1:9090"
sec = os.environ.get("VPN_API_SECRET", "")
limit = int(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1].isdigit() else 20
try:
    headers = {"Authorization": f"Bearer {sec}"} if sec else {}
    req = urllib.request.Request(base + "/connections", headers=headers)
    with urllib.request.urlopen(req, timeout=4) as r:
        conns = json.loads(r.read().decode()).get("connections") or []
except Exception as e:
    print(f"API недоступен ({base}): {e}")
    raise SystemExit(1)

if not conns:
    print("Активных соединений сейчас нет.")
    raise SystemExit(0)

print(f"{'ХОСТ':<36} {'ПРАВИЛО':<28} {'МАРШРУТ'}")
print("-" * 92)
for c in conns[-limit:]:
    m = c.get("metadata", {})
    host = m.get("host") or m.get("sniffHost") or m.get("destinationIP") or "?"
    port = m.get("destinationPort", "")
    hp = f"{host}:{port}" if port else host
    rule = c.get("rule", "")
    rp = c.get("rulePayload", "")
    r_str = f"{rule}({rp})" if rp else rule
    chain = " <- ".join(c.get("chains") or [])
    print(f"{hp[:35]:<36} {r_str[:27]:<28} {chain}")
PY
}

_vpn_macos_plist() {
  if [ -f "/Library/LaunchDaemons/sh.brew.mihomo.plist" ]; then
    echo "/Library/LaunchDaemons/sh.brew.mihomo.plist"
  elif [ -f "/Library/LaunchDaemons/homebrew.mxcl.mihomo.plist" ]; then
    echo "/Library/LaunchDaemons/homebrew.mxcl.mihomo.plist"
  fi
}

_vpn_doctor() {
  local cfg_dir="$1"
  local mihomo_bin
  mihomo_bin="$(command -v mihomo 2>/dev/null || echo "/opt/homebrew/bin/mihomo")"
  local preset sec
  preset="$(_vpn_get_preset "$cfg_dir")"
  sec="$(_vpn_get_secret "$cfg_dir")"

  echo "=== mihomo-lite doctor ==="
  local proc
  proc="$(ps -Ao pid,%cpu,rss,comm | awk '/[m]ihomo/ {printf "PID %s | CPU %s%% | RAM %.1f MB", $1, $2, $3/1024}')"
  if [ -n "$proc" ]; then
    echo "[OK] Процесс: $proc"
  else
    echo "[FAIL] Процесс mihomo не запущен (выполните: vpn on)"
  fi

  if [ -f "$cfg_dir/config.yaml" ]; then
    if "$mihomo_bin" -t -d "$cfg_dir" >/dev/null 2>&1; then
      echo "[OK] Конфиг валиден ($cfg_dir/config.yaml | пресет: $preset)"
    else
      echo "[FAIL] Ошибка в конфиге: $cfg_dir/config.yaml"
    fi
  else
    echo "[FAIL] Конфиг не найден: $cfg_dir/config.yaml (выполните: vpn add <URL>)"
  fi

  local ver_json=""
  ver_json="$(_vpn_curl_api "$cfg_dir" --max-time 2 "http://127.0.0.1:9090/version" 2>/dev/null || true)"
  if [ -n "$ver_json" ]; then
    local ver auth_state="защищён токеном"
    ver="$(printf '%s' "$ver_json" | grep -oE '"version":"[^"]+"' | cut -d'"' -f4)"
    [ -z "$sec" ] && auth_state="без токена — выполните vpn update"
    echo "[OK] API 127.0.0.1:9090 отвечает (mihomo ${ver:-ok}, $auth_state)"
    if command -v python3 >/dev/null 2>&1; then
      VPN_API_SECRET="$sec" python3 - <<'PY'
import os, json, urllib.request
sec = os.environ.get("VPN_API_SECRET", "")
headers = {"Authorization": f"Bearer {sec}"} if sec else {}
req = urllib.request.Request("http://127.0.0.1:9090/configs", headers=headers)
with urllib.request.urlopen(req, timeout=3) as r:
    c = json.loads(r.read().decode())
tun_on = bool((c.get("tun") or {}).get("enable"))
sniff_on = bool(c.get("sniffing"))
print(f"[{'OK' if tun_on else 'FAIL'}] TUN: {'включён' if tun_on else 'выключен'} | Sniffer: {'включён' if sniff_on else 'выключен'} | Режим: {c.get('mode')}")
PY
    fi
  else
    echo "[FAIL] API 127.0.0.1:9090 недоступен (или неверный api.secret)"
  fi

  if curl -fsSI --max-time 4 "https://ya.ru" >/dev/null 2>&1; then
    echo "[OK] Доступ к РФ-сайтам (ya.ru) работает"
  else
    echo "[WARN] ya.ru не ответил за 4с"
  fi

  if curl -fsSI --max-time 4 "https://www.gstatic.com/generate_204" >/dev/null 2>&1; then
    echo "[OK] Доступ к зарубежным сайтам работает"
  else
    echo "[WARN] gstatic.com не ответил за 4с"
  fi
}

_vpn_help() {
  cat <<'EOF'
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
  autostart [on|off|status]            Автозапуск VPN при старте системы
  autoupdate [on [часы]|off|status]    Автообновление подписки (по умолч. раз в 2 ч.)
  upgrade                              Обновить бинарник ядра mihomo
  uninstall                            Полное удаление сервисов, конфигов и алиаса
  help                                 Показать эту справку
EOF
}

vpn() {
  local os
  os="$(uname -s)"
  local cfg_dir="/opt/homebrew/etc/mihomo"
  if [ "$os" = "Darwin" ] && [ ! -d "/opt/homebrew" ]; then
    cfg_dir="/usr/local/etc/mihomo"
  elif [ "$os" = "Linux" ]; then
    cfg_dir="/etc/mihomo"
  fi

  case "${1:-status}" in
    on)
      if [ ! -f "$cfg_dir/config.yaml" ]; then
        echo "Ошибка: конфиг не найден ($cfg_dir/config.yaml)"
        echo "Сначала добавьте подписку: vpn add <URL>"
        return 1
      fi
      if [ "$os" = "Darwin" ]; then
        if [ -f "$cfg_dir/autostart.off" ]; then
          sudo brew services run mihomo
        else
          sudo brew services start mihomo
        fi
      else
        sudo systemctl start mihomo
      fi
      local i=0 started=0
      while [ $i -lt 6 ]; do
        if _vpn_curl_api "$cfg_dir" --max-time 1 "http://127.0.0.1:9090/version" >/dev/null 2>&1; then
          started=1
          break
        fi
        sleep 0.5
        i=$((i + 1))
      done
      if [ "$started" = "1" ]; then
        echo "VPN ON (mihomo TUN)"
      else
        echo "Ошибка: mihomo не ответил на http://127.0.0.1:9090. Проверьте конфиг: mihomo -t -d $cfg_dir"
        return 1
      fi
      ;;
    off)
      if [ "$os" = "Darwin" ]; then
        sudo brew services stop mihomo
      else
        sudo systemctl stop mihomo
      fi
      echo "VPN OFF"
      ;;
    restart)
      if [ ! -f "$cfg_dir/config.yaml" ]; then
        echo "Ошибка: конфиг не найден ($cfg_dir/config.yaml)"
        return 1
      fi
      if [ "$os" = "Darwin" ]; then
        if [ -f "$cfg_dir/autostart.off" ]; then
          sudo brew services stop mihomo >/dev/null 2>&1 || true
          sudo brew services run mihomo
        else
          sudo brew services restart mihomo
        fi
      else
        sudo systemctl restart mihomo
      fi
      echo "VPN перезапущен"
      ;;
    add)
      if [ -z "$2" ]; then
        echo "Использование: vpn add <ссылка_на_подписку>"
        return 1
      fi
      if [ ! -f "$cfg_dir/preset.txt" ]; then
        if [ -t 0 ]; then
          echo "Выберите пресет правил:"
          echo "  1) smart-ru  — готовый пресет (РФ напрямую, YouTube/Discord/Telegram/AI/Игры/Торрент) [по умолчанию]"
          echo "  2) custom    — пустая база под свои правила (локалка напрямую, остальное через VPN)"
          echo "  3) provider  — оставить правила из самой Clash-подписки"
          printf "Выбор [1-3, Enter = 1]: "
          local choice=""
          read -r choice
          case "$choice" in
            2|custom)   _vpn_save_preset "$cfg_dir" "custom" ;;
            3|provider) _vpn_save_preset "$cfg_dir" "provider" ;;
            *)          _vpn_save_preset "$cfg_dir" "smart-ru" ;;
          esac
        else
          _vpn_save_preset "$cfg_dir" "smart-ru"
        fi
      fi
      _vpn_update_cfg "$cfg_dir" "$2" || return 1
      if pgrep -x mihomo >/dev/null 2>&1; then
        _vpn_reload "$cfg_dir"
      else
        echo "Подписка добавлена. Запустите VPN: vpn on"
      fi
      ;;
    update)
      _vpn_update_cfg "$cfg_dir" || return 1
      if pgrep -x mihomo >/dev/null 2>&1; then
        _vpn_reload "$cfg_dir"
      else
        echo "Запустите VPN: vpn on"
      fi
      ;;
    preset)
      local cur_p
      cur_p="$(_vpn_get_preset "$cfg_dir")"
      if [ -z "$2" ]; then
        echo "Текущий пресет: $cur_p"
        echo "Доступные пресеты:"
        echo "  smart-ru  — готовый пресет (РФ напрямую, YouTube/Discord/Telegram/AI/Игры/Торрент)"
        echo "  custom    — пустая база под свои правила (локалка напрямую, остальное через VPN)"
        echo "  provider  — оставить правила из самой Clash-подписки"
        echo "Сменить: vpn preset <smart-ru|custom|provider>"
        return 0
      fi
      case "$2" in
        smart-ru|custom|provider)
          _vpn_save_preset "$cfg_dir" "$2"
          if ! _vpn_update_cfg "$cfg_dir"; then
            _vpn_save_preset "$cfg_dir" "$cur_p"
            echo "Откат пресета обратно на: $cur_p"
            return 1
          fi
          echo "Пресет активирован: $2"
          if [ "$2" = "custom" ]; then
            echo "Добавляйте свои правила: vpn rule add direct site.ru | vpn rule add vpn site.com"
          fi
          pgrep -x mihomo >/dev/null 2>&1 && _vpn_reload "$cfg_dir"
          ;;
        *)
          echo "Неизвестный пресет: $2 (доступно: smart-ru, custom, provider)"
          return 1
          ;;
      esac
      ;;
    mode)
      if [ -z "$2" ]; then
        local m
        m="$(_vpn_curl_api "$cfg_dir" --max-time 3 http://127.0.0.1:9090/configs 2>/dev/null | grep -oE '"mode":"[^"]+"' | head -n1 | cut -d'"' -f4)"
        [ -z "$m" ] && m="$(_vpn_get_mode "$cfg_dir") (сохранён)"
        echo "Текущий режим: $m"
        echo "Переключить: vpn mode <rule|global|direct>"
        return 0
      fi
      local m_lc
      m_lc="$(printf '%s' "$2" | tr '[:upper:]' '[:lower:]')"
      case "$m_lc" in
        rule|global|direct)
          _vpn_save_mode "$cfg_dir" "$m_lc"
          if pgrep -x mihomo >/dev/null 2>&1; then
            if _vpn_curl_api "$cfg_dir" --max-time 4 -X PATCH "http://127.0.0.1:9090/configs" \
              -H "Content-Type: application/json" \
              -d "{\"mode\":\"$m_lc\"}" >/dev/null 2>&1; then
              echo "Режим переключён и сохранён: $m_lc"
            else
              echo "Режим сохранён ($m_lc), но API недоступен — применится при следующем запуске/update"
            fi
          else
            echo "Режим сохранён: $m_lc (применится при запуске)"
          fi
          ;;
        *)
          echo "Неизвестный режим: $2 (доступно: rule, global, direct)"
          return 1
          ;;
      esac
      ;;
    ping)
      _vpn_api_ping "$cfg_dir" "${2:-}"
      ;;
    use)
      _vpn_api_use "$cfg_dir" "${2:-}" "${3:-}"
      ;;
    trace|logs)
      _vpn_api_trace "$cfg_dir" "${2:-20}"
      ;;
    doctor)
      _vpn_doctor "$cfg_dir"
      ;;
    ui)
      local sec ui_url="http://127.0.0.1:9090/ui/"
      sec="$(_vpn_get_secret "$cfg_dir")"
      if [ -n "$sec" ]; then
        ui_url="http://127.0.0.1:9090/ui/?hostname=127.0.0.1&port=9090&secret=$sec"
      fi
      if [ "$os" = "Darwin" ]; then
        open "$ui_url"
      else
        xdg-open "$ui_url" >/dev/null 2>&1 &
      fi
      ;;
    rule|rules)
      local rf="$cfg_dir/custom-rules.txt"
      case "${2:-list}" in
        add)
          if [ -z "$3" ]; then
            echo "Примеры:"
            echo "  vpn rule add direct sberbank.ru"
            echo "  vpn rule add vpn chatgpt.com"
            echo "  vpn rule add block ads.example.com"
            echo "  vpn rule add \"DOMAIN-SUFFIX,example.com,DIRECT\""
            return 1
          fi
          local resolved_rule
          resolved_rule="$(_vpn_resolve_rule "$cfg_dir" "$3" "${4:-}")" || {
            echo "Ошибка: некорректный домен, IP/CIDR или формат правила."
            echo "Примеры: vpn rule add direct sberbank.ru | vpn rule add vpn 1.2.3.4"
            return 1
          }
          local rf_bak="" had_rf="0"
          if [ -f "$rf" ]; then
            had_rf="1"
            rf_bak="$(mktemp /tmp/mihomo_rfbak.XXXXXX)"
            cp "$rf" "$rf_bak"
          fi
          if [ "$os" = "Linux" ]; then
            printf '%s\n' "$resolved_rule" | sudo tee -a "$rf" >/dev/null
          else
            mkdir -p "$cfg_dir"
            printf '%s\n' "$resolved_rule" >> "$rf"
          fi
          echo "Проверяю правило: $resolved_rule"
          if ! _vpn_update_cfg "$cfg_dir"; then
            if [ "$had_rf" = "1" ]; then
              if [ "$os" = "Linux" ]; then sudo cp "$rf_bak" "$rf"; else cp "$rf_bak" "$rf"; fi
              rm -f "$rf_bak"
            else
              if [ "$os" = "Linux" ]; then sudo rm -f "$rf"; else rm -f "$rf"; fi
            fi
            echo "Правило откачено из $rf"
            return 1
          fi
          [ -n "$rf_bak" ] && rm -f "$rf_bak"
          echo "Правило добавлено: $resolved_rule"
          pgrep -x mihomo >/dev/null 2>&1 && _vpn_reload "$cfg_dir"
          ;;
        rm|remove|del)
          if [ -z "$3" ]; then
            echo "Использование: vpn rule rm <номер_строки|подстрока>"
            return 1
          fi
          if [ ! -s "$rf" ]; then
            echo "Кастомных правил нет ($rf)"
            return 1
          fi
          local tmp_rf
          tmp_rf="$(mktemp /tmp/mihomo_rfrm.XXXXXX)"
          case "$3" in
            *[!0-9]*)
              grep -vF "$3" "$rf" > "$tmp_rf" || true
              ;;
            *)
              awk -v n="$3" 'NR != n { print }' "$rf" > "$tmp_rf"
              ;;
          esac
          if cmp -s "$rf" "$tmp_rf"; then
            echo "Совпадений не найдено: $3"
            rm -f "$tmp_rf"
            return 1
          fi
          if [ "$os" = "Linux" ]; then
            sudo install -m 644 "$tmp_rf" "$rf"
            rm -f "$tmp_rf"
          else
            mv "$tmp_rf" "$rf"
          fi
          echo "Правило удалено"
          _vpn_update_cfg "$cfg_dir" || return 1
          pgrep -x mihomo >/dev/null 2>&1 && _vpn_reload "$cfg_dir"
          ;;
        edit)
          local before_hash="" after_hash=""
          [ -f "$rf" ] && before_hash="$(cksum "$rf" 2>/dev/null || true)"
          if [ "$os" = "Linux" ]; then
            sudo "${EDITOR:-nano}" "$rf"
          else
            mkdir -p "$cfg_dir"
            "${EDITOR:-nano}" "$rf"
          fi
          [ -f "$rf" ] && after_hash="$(cksum "$rf" 2>/dev/null || true)"
          if [ "$before_hash" != "$after_hash" ]; then
            echo "Применяю изменения из $rf..."
            _vpn_update_cfg "$cfg_dir" && pgrep -x mihomo >/dev/null 2>&1 && _vpn_reload "$cfg_dir"
          fi
          ;;
        apply)
          _vpn_update_cfg "$cfg_dir" || return 1
          pgrep -x mihomo >/dev/null 2>&1 && _vpn_reload "$cfg_dir"
          ;;
        list)
          if [ -s "$rf" ]; then
            nl -ba "$rf"
          else
            echo "Кастомных правил пока нет ($rf)"
          fi
          ;;
        *)
          echo "Неизвестная подкоманда: vpn rule $2"
          echo "Доступно: list, add, rm, edit, apply"
          return 1
          ;;
      esac
      ;;
    help|-h|--help)
      _vpn_help
      ;;
    status)
      local proc
      proc=$(ps -Ao pid,%cpu,rss,comm | awk '/[m]ihomo/ {printf "PID %s | CPU %s%% | RAM %.1f MB\n", $1, $2, $3/1024}')
      if [ -z "$proc" ]; then
        echo "mihomo: stopped"
        return 1
      fi
      echo "$proc"
      local cur_preset sec
      cur_preset="$(_vpn_get_preset "$cfg_dir")"
      sec="$(_vpn_get_secret "$cfg_dir")"
      if command -v python3 >/dev/null 2>&1; then
        VPN_API_SECRET="$sec" python3 - "$cur_preset" "$cfg_dir" <<'PY'
import os, sys, time, json, urllib.request, urllib.parse

preset = sys.argv[1] if len(sys.argv) > 1 else "provider"
cfg_dir = sys.argv[2] if len(sys.argv) > 2 else ""
sec = os.environ.get("VPN_API_SECRET", "")
base = "http://127.0.0.1:9090"

def get(path):
    headers = {"Authorization": f"Bearer {sec}"} if sec else {}
    req = urllib.request.Request(base + path, headers=headers)
    with urllib.request.urlopen(req, timeout=4) as r:
        return json.loads(r.read().decode())

age_str = ""
cfg_file = os.path.join(cfg_dir, "config.yaml") if cfg_dir else ""
if cfg_file and os.path.exists(cfg_file):
    mins = int((time.time() - os.path.getmtime(cfg_file)) // 60)
    if mins < 60:
        age_str = f" | Обновлён: {mins} мин. назад"
    elif mins < 1440:
        age_str = f" | Обновлён: {mins // 60} ч. назад"
    else:
        age_str = f" | Обновлён: {mins // 1440} дн. назад"

try:
    cfg = get("/configs")
    rules = get("/rules").get("rules", [])
    proxies = get("/proxies").get("proxies", {})
except Exception as e:
    print(f"API недоступен ({base}): {e}")
    raise SystemExit(0)

print(f"Режим: {cfg.get('mode')} | Пресет: {preset} | Правил: {len(rules)}{age_str}")

log_file = os.path.join(cfg_dir, "autoupdate.log") if cfg_dir else ""
if log_file and os.path.exists(log_file):
    try:
        last_line = [ln.strip() for ln in open(log_file, errors="ignore") if ln.strip()][-1]
        if "[ERROR]" in last_line:
            print(f"[!] Последнее автообновление завершилось с ошибкой: {last_line}")
    except Exception:
        pass

main_group = "Зарубежные сайты" if "Зарубежные сайты" in proxies else ("PROXY" if "PROXY" in proxies else "GLOBAL")
if main_group == "GLOBAL":
    for name, info in proxies.items():
        if info.get("type") == "Selector" and name != "GLOBAL" and "now" in info:
            main_group = name
            break

cur = main_group
chain = []
visited = set()
while cur in proxies and "now" in proxies[cur] and cur not in visited:
    visited.add(cur)
    nxt = proxies[cur]["now"]
    chain.append(nxt)
    cur = nxt

server = chain[-1] if chain else main_group
ping_str = "—"
try:
    q = urllib.parse.quote(server, safe="")
    d = get(f"/proxies/{q}/delay?url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204&timeout=3000")
    ping_str = f"{d.get('delay')} ms"
except Exception:
    hist = proxies.get(server, {}).get("history") or []
    if hist:
        ping_str = f"{hist[-1].get('delay')} ms (cached)"

print(f"Сервер ({main_group}): {' -> '.join(chain) if chain else server}")
print(f"Пинг: {ping_str}")
PY
      else
        local mode rules_cnt
        mode="$(_vpn_curl_api "$cfg_dir" --max-time 3 http://127.0.0.1:9090/configs 2>/dev/null | grep -oE '"mode":"[^"]+"' | head -n1 | cut -d'"' -f4)"
        rules_cnt="$(_vpn_curl_api "$cfg_dir" --max-time 3 http://127.0.0.1:9090/rules 2>/dev/null | grep -o '"type":' | wc -l | tr -d ' ')"
        echo "Режим: ${mode:-unknown} | Пресет: $cur_preset | Правил: ${rules_cnt:-0}"
      fi
      ;;
    autostart)
      local sub="${2:-status}"
      if [ "$os" = "Darwin" ]; then
        local plist
        plist="$(_vpn_macos_plist)"
        case "$sub" in
          on)
            rm -f "$cfg_dir/autostart.off"
            sudo brew services start mihomo
            plist="$(_vpn_macos_plist)"
            if [ -n "$plist" ]; then
              sudo plutil -replace RunAtLoad -bool true "$plist" 2>/dev/null || true
              sudo plutil -replace KeepAlive -bool true "$plist" 2>/dev/null || true
            fi
            echo "Автозапуск VPN включён (launchd)"
            ;;
          off)
            mkdir -p "$cfg_dir"
            : > "$cfg_dir/autostart.off"
            if [ -n "$plist" ]; then
              sudo plutil -replace RunAtLoad -bool false "$plist" 2>/dev/null || true
              sudo plutil -replace KeepAlive -bool false "$plist" 2>/dev/null || true
            fi
            echo "Автозапуск VPN выключен (vpn on теперь будет запускать сессию без регистрации в автозагрузке)"
            ;;
          status)
            if [ ! -f "$cfg_dir/autostart.off" ] && [ -n "$plist" ] && plutil -extract RunAtLoad raw "$plist" 2>/dev/null | grep -qi true; then
              echo "Автозапуск VPN: включён ($plist)"
            else
              echo "Автозапуск VPN: выключен"
            fi
            ;;
          *) echo "Использование: vpn autostart <on|off|status>"; return 1 ;;
        esac
      else
        case "$sub" in
          on)     sudo systemctl enable mihomo && echo "Автозапуск VPN включён (systemd)" ;;
          off)    sudo systemctl disable mihomo && echo "Автозапуск VPN выключен" ;;
          status) systemctl is-enabled mihomo 2>/dev/null || echo "disabled" ;;
          *)      echo "Использование: vpn autostart <on|off|status>"; return 1 ;;
        esac
      fi
      ;;
    autoupdate)
      local sub="${2:-status}"
      local hours_arg="${3:-}"
      local hours=2
      case "$sub" in
        [0-9]*)
          hours_arg="$sub"
          sub="on"
          ;;
      esac
      if [ "$sub" = "on" ] && [ -n "$hours_arg" ]; then
        if ! printf '%s' "$hours_arg" | grep -qE '^[0-9]+$' || [ "$hours_arg" -lt 1 ] || [ "$hours_arg" -gt 720 ]; then
          echo "Ошибка: укажите интервал в часах от 1 до 720 (например: vpn autoupdate on 4)"
          return 1
        fi
        hours="$hours_arg"
      fi
      local script_path="${_VPN_SCRIPT_PATH:-$HOME/Developments/mihomo-lite/vpn.zsh}"
      local log_file="$cfg_dir/autoupdate.log"
      local hours_file="$cfg_dir/autoupdate.hours"
      local cur_h="2"
      [ -s "$hours_file" ] && cur_h="$(tr -d ' \t\r\n' < "$hours_file")"
      if [ "$os" = "Darwin" ]; then
        local agent="$HOME/Library/LaunchAgents/com.mihomo-lite.autoupdate.plist"
        case "$sub" in
          on)
            local sec_interval=$((hours * 3600))
            mkdir -p "$HOME/Library/LaunchAgents" "$cfg_dir"
            printf '%s\n' "$hours" > "$hours_file"
            cat > "$agent" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.mihomo-lite.autoupdate</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/zsh</string>
    <string>-c</string>
    <string>source "$script_path" &amp;&amp; if vpn update >> "$log_file" 2>&amp;1; then echo "[OK] \$(date '+%Y-%m-%d %H:%M:%S')" >> "$log_file"; else echo "[ERROR] \$(date '+%Y-%m-%d %H:%M:%S') update failed" >> "$log_file"; fi</string>
  </array>
  <key>StartInterval</key><integer>$sec_interval</integer>
  <key>RunAtLoad</key><false/>
</dict>
</plist>
EOF
            launchctl unload "$agent" 2>/dev/null || true
            launchctl load "$agent"
            echo "Автообновление подписки включено: каждые $hours ч. (лог: $log_file)"
            ;;
          off)
            launchctl unload "$agent" 2>/dev/null || true
            rm -f "$agent" "$hours_file"
            echo "Автообновление подписки выключено"
            ;;
          status)
            if [ -f "$agent" ]; then
              echo "Автообновление: включено (каждые $cur_h ч.)"
              [ -f "$log_file" ] && tail -n 1 "$log_file"
            else
              echo "Автообновление: выключено (включить: vpn autoupdate on [часы], по умолч. 2 ч.)"
            fi
            ;;
          *) echo "Использование: vpn autoupdate <on [часы]|off|status>"; return 1 ;;
        esac
      else
        case "$sub" in
          on)
            sudo mkdir -p "$cfg_dir"
            printf '%s\n' "$hours" | sudo tee "$hours_file" >/dev/null
            sudo chmod 644 "$hours_file"
            sudo tee /etc/systemd/system/mihomo-update.service >/dev/null <<EOF
[Unit]
Description=mihomo-lite subscription auto-update
After=network-online.target

[Service]
Type=oneshot
ExecStart=/usr/bin/env bash -c 'source "$script_path" && if vpn update >> "$log_file" 2>&1; then echo "[OK] \$(date "+%%Y-%%m-%%d %%H:%%M:%%S")" >> "$log_file"; else echo "[ERROR] \$(date "+%%Y-%%m-%%d %%H:%%M:%%S") update failed" >> "$log_file"; fi'
EOF
            sudo tee /etc/systemd/system/mihomo-update.timer >/dev/null <<EOF
[Unit]
Description=Periodic mihomo-lite subscription update (every ${hours}h)

[Timer]
OnBootSec=5min
OnUnitActiveSec=${hours}h
Persistent=true

[Install]
WantedBy=timers.target
EOF
            sudo systemctl daemon-reload
            sudo systemctl enable --now mihomo-update.timer
            echo "Автообновление подписки включено: каждые $hours ч. (лог: $log_file)"
            ;;
          off)
            sudo systemctl disable --now mihomo-update.timer 2>/dev/null || true
            sudo rm -f /etc/systemd/system/mihomo-update.timer /etc/systemd/system/mihomo-update.service "$hours_file"
            sudo systemctl daemon-reload
            echo "Автообновление подписки выключено"
            ;;
          status)
            if systemctl is-enabled mihomo-update.timer >/dev/null 2>&1; then
              echo "Автообновление: включено (каждые $cur_h ч.)"
            else
              echo "Автообновление: выключено (включить: vpn autoupdate on [часы], по умолч. 2 ч.)"
            fi
            [ -f "$log_file" ] && tail -n 1 "$log_file"
            ;;
          *) echo "Использование: vpn autoupdate <on [часы]|off|status>"; return 1 ;;
        esac
      fi
      ;;
    upgrade)
      if [ "$os" = "Darwin" ]; then
        echo "Обновляю mihomo через Homebrew..."
        brew upgrade mihomo
        pgrep -x mihomo >/dev/null 2>&1 && vpn restart
      else
        local arch asset_arch tag dl_url tmp_gz
        arch="$(uname -m)"
        case "$arch" in
          x86_64|amd64) asset_arch="linux-amd64-compatible" ;;
          aarch64|arm64) asset_arch="linux-arm64" ;;
          *) echo "Неподдерживаемая архитектура: $arch"; return 1 ;;
        esac
        tag="$(curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/MetaCubeX/mihomo/releases/latest | awk -F/ '{print $NF}')"
        if [ -z "$tag" ]; then
          echo "Не удалось проверить последнюю версию на GitHub"
          return 1
        fi
        if command -v mihomo >/dev/null 2>&1 && mihomo -v 2>/dev/null | grep -qF "$tag"; then
          echo "У вас уже установлена последняя версия mihomo ($tag)"
          return 0
        fi
        dl_url="https://github.com/MetaCubeX/mihomo/releases/download/${tag}/mihomo-${asset_arch}-${tag}.gz"
        tmp_gz="$(mktemp /tmp/mihomo.XXXXXX.gz)"
        echo "Скачиваю mihomo $tag..."
        curl -fsSL "$dl_url" -o "$tmp_gz" || { rm -f "$tmp_gz"; return 1; }
        gzip -t "$tmp_gz" || { echo "Ошибка: архив повреждён"; rm -f "$tmp_gz"; return 1; }
        gzip -d "$tmp_gz"
        chmod +x "${tmp_gz%.gz}"
        "${tmp_gz%.gz}" -v >/dev/null 2>&1 || { echo "Ошибка: бинарник не запускается"; rm -f "${tmp_gz%.gz}"; return 1; }
        sudo install -m 755 "${tmp_gz%.gz}" /usr/local/bin/mihomo
        rm -f "${tmp_gz%.gz}"
        echo "mihomo обновлён до $tag"
        pgrep -x mihomo >/dev/null 2>&1 && sudo systemctl restart mihomo
      fi
      ;;
    uninstall)
      printf "Удалить mihomo-lite (сервис, конфиги в %s и строку из rc-файла)? [y/N]: " "$cfg_dir"
      local ans=""
      read -r ans
      case "$ans" in
        y|Y|yes|YES) ;;
        *) echo "Отменено."; return 0 ;;
      esac
      if [ "$os" = "Darwin" ]; then
        sudo brew services stop mihomo 2>/dev/null || true
        launchctl unload "$HOME/Library/LaunchAgents/com.mihomo-lite.autoupdate.plist" 2>/dev/null || true
        rm -f "$HOME/Library/LaunchAgents/com.mihomo-lite.autoupdate.plist"
        rm -rf "$cfg_dir"
      else
        sudo systemctl disable --now mihomo 2>/dev/null || true
        sudo systemctl disable --now mihomo-update.timer 2>/dev/null || true
        sudo rm -f /etc/systemd/system/mihomo.service /etc/systemd/system/mihomo-update.service /etc/systemd/system/mihomo-update.timer
        sudo systemctl daemon-reload
        sudo rm -rf "$cfg_dir"
      fi
      local rc
      for rc in "$HOME/.zshrc" "$HOME/.bashrc"; do
        if [ -f "$rc" ] && grep -q "mihomo-lite/vpn.zsh" "$rc"; then
          local tmp_rc
          tmp_rc="$(mktemp /tmp/mihomo_rc.XXXXXX)"
          grep -v "mihomo-lite/vpn.zsh" "$rc" > "$tmp_rc"
          mv "$tmp_rc" "$rc"
          echo "Удалена строка подключения из $rc"
        fi
      done
      echo "mihomo-lite удалён. Бинарник mihomo (если больше не нужен) можно удалить вручную."
      ;;
    *)
      echo "Неизвестная команда: $1"
      _vpn_help
      return 1
      ;;
  esac
}

if [ -n "${ZSH_VERSION:-}" ]; then
  _vpn_zsh_complete() {
    local -a cmds presets modes rules toggles
    cmds=(on off restart status add update ui ping use mode trace doctor preset rule autostart autoupdate upgrade uninstall help)
    presets=(smart-ru custom provider)
    modes=(rule global direct)
    rules=(list add rm edit apply)
    toggles=(on off status)
    if (( CURRENT == 2 )); then
      compadd -a cmds
    elif (( CURRENT == 3 )); then
      case "${words[2]}" in
        preset) compadd -a presets ;;
        mode) compadd -a modes ;;
        rule|rules) compadd -a rules ;;
        autostart|autoupdate) compadd -a toggles ;;
      esac
    elif [ "$CURRENT" -eq 4 ] && { [ "${words[2]}" = "rule" ] || [ "${words[2]}" = "rules" ]; } && [ "${words[3]}" = "add" ]; then
      compadd direct vpn block ai yt tg ds games torrent
    fi
  }
  command -v compdef >/dev/null 2>&1 && compdef _vpn_zsh_complete vpn
elif [ -n "${BASH_VERSION:-}" ]; then
  _vpn_bash_complete() {
    local cur="${COMP_WORDS[COMP_CWORD]}"
    if [ "$COMP_CWORD" -eq 1 ]; then
      COMPREPLY=($(compgen -W "on off restart status add update ui ping use mode trace doctor preset rule autostart autoupdate upgrade uninstall help" -- "$cur"))
    elif [ "$COMP_CWORD" -eq 2 ]; then
      case "${COMP_WORDS[1]}" in
        preset) COMPREPLY=($(compgen -W "smart-ru custom provider" -- "$cur")) ;;
        mode) COMPREPLY=($(compgen -W "rule global direct" -- "$cur")) ;;
        rule|rules) COMPREPLY=($(compgen -W "list add rm edit apply" -- "$cur")) ;;
        autostart|autoupdate) COMPREPLY=($(compgen -W "on off status" -- "$cur")) ;;
      esac
    elif [ "$COMP_CWORD" -eq 3 ] && [ "${COMP_WORDS[2]}" = "add" ]; then
      COMPREPLY=($(compgen -W "direct vpn block ai yt tg ds games torrent" -- "$cur"))
    fi
  }
  complete -F _vpn_bash_complete vpn
fi

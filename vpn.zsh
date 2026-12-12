# Lightweight mihomo VPN (TUN mode) for macOS & Linux (zsh/bash, zero external dependencies)
_vpn_reload() {
  local cfg_dir="$1"
  if ! pgrep -x mihomo >/dev/null 2>&1; then
    return 1
  fi
  if curl -fsS --max-time 5 -X PUT "http://127.0.0.1:9090/configs?force=true" \
    -H "Content-Type: application/json" \
    -d "{\"path\":\"$cfg_dir/config.yaml\"}" >/dev/null 2>&1; then
    echo "mihomo перезагружен с новым конфигом"
    return 0
  else
    echo "Внимание: mihomo запущен, но не удалось перезагрузить через API (http://127.0.0.1:9090). Выполните: vpn restart"
    return 1
  fi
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

  echo "Скачиваю свежую подписку..."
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

    echo "Обнаружена V2Ray/base64 подписка — создаю лёгкий Clash-конфиг..."
    if [ "$os" = "Linux" ]; then
      sudo install -m 600 "$tmp_raw" "$cfg_dir/sub.txt"
    else
      mkdir -p "$cfg_dir"
      cp "$tmp_raw" "$cfg_dir/sub.txt"
      chmod 600 "$cfg_dir/sub.txt"
    fi
    rm -f "$tmp_raw"
    cat > "$tmp_new" <<'EOF'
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
EOF
  else
  local has_cors="0" has_ec="0" has_sniffer="0" has_ru="0" ru_target="DIRECT"
  grep -q '^external-controller-cors:' "$tmp_raw" && has_cors="1"
  grep -q '^external-controller:' "$tmp_raw" && has_ec="1"
  grep -q '^sniffer:' "$tmp_raw" && has_sniffer="1"
  grep -q 'DOMAIN-SUFFIX,ru,' "$tmp_raw" && has_ru="1"
  grep -q 'name: Российские сайты' "$tmp_raw" && ru_target="Российские сайты"

  awk -v has_cors="$has_cors" -v has_ec="$has_ec" -v has_sniffer="$has_sniffer" -v has_ru="$has_ru" -v ru_target="$ru_target" '
    function print_extra() {
      if (has_cors == "0") {
        print "external-controller-cors:"
        print "  allow-origins:"
        print "    - \"*\""
        print "  allow-private-network: true"
      }
      print "external-ui: ui"
      print "external-ui-url: \"https://github.com/Zephyruso/zashboard/releases/latest/download/dist.zip\""
      print "find-process-mode: off"
      print "geodata-loader: memconservative"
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
      in_tun = 0; in_sniffer = 0; tun_done = 0; sniffer_done = 0; ec_done = 0; ru_done = 0
    }
    /^(external-ui|external-ui-url|find-process-mode|geodata-loader):/ { next }
    /^unified-delay:/ { print "unified-delay: false"; next }
    /^log-level:/ { print "log-level: error"; next }
    /^tcp-concurrent:/ { print "tcp-concurrent: false"; next }
    /^external-controller:/ && ec_done == 0 {
      print $0
      print_extra()
      ec_done = 1
      next
    }
    /^tun:/ { in_tun = 1; in_sniffer = 0; print; next }
    /^sniffer:/ { in_sniffer = 1; in_tun = 0; print; next }
    /^[^ \t#]/ { in_tun = 0; in_sniffer = 0 }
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
    has_ru == "0" && !ru_done && /^[ \t]+-[ \t]+MATCH,/ {
      print "  - DOMAIN-SUFFIX,ru," ru_target
      print "  - DOMAIN-SUFFIX,su," ru_target
      print "  - DOMAIN-SUFFIX,xn--p1ai," ru_target
      ru_done = 1
      print; next
    }
    { print }
  ' "$tmp_raw" > "$tmp_new"
  rm -f "$tmp_raw"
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
    [ -f "$cfg" ] && sudo cp "$cfg" "$bak_cfg"
    sudo install -m 644 "$tmp_new" "$cfg"
    rm -f "$tmp_new"
  else
    [ -f "$cfg" ] && cp "$cfg" "$bak_cfg"
    mv "$tmp_new" "$cfg"
  fi
  echo "Конфиг обновлён успешно!"
}

_vpn_help() {
  cat <<'EOF'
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
  rule edit             Открыть custom-rules.txt в редакторе
  rule apply            Применить изменения из custom-rules.txt
  help                  Показать эту справку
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
        sudo brew services start mihomo
      else
        sudo systemctl start mihomo
      fi
      local i=0 started=0
      while [ $i -lt 6 ]; do
        if curl -fsS --max-time 1 "http://127.0.0.1:9090/version" >/dev/null 2>&1; then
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
        sudo brew services restart mihomo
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
    ui)
      if [ "$os" = "Darwin" ]; then
        open "http://127.0.0.1:9090/ui"
      else
        xdg-open "http://127.0.0.1:9090/ui" >/dev/null 2>&1 &
      fi
      ;;
    rule|rules)
      local rf="$cfg_dir/custom-rules.txt"
      case "${2:-list}" in
        add)
          if [ -z "$3" ]; then
            echo "Использование: vpn rule add \"DOMAIN-SUFFIX,example.com,DIRECT\""
            return 1
          fi
          local rf_bak="" had_rf="0"
          if [ -f "$rf" ]; then
            had_rf="1"
            rf_bak="$(mktemp /tmp/mihomo_rfbak.XXXXXX)"
            cp "$rf" "$rf_bak"
          fi
          if [ "$os" = "Linux" ]; then
            printf '%s\n' "$3" | sudo tee -a "$rf" >/dev/null
          else
            mkdir -p "$cfg_dir"
            printf '%s\n' "$3" >> "$rf"
          fi
          echo "Проверяю правило: $3"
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
          echo "Правило добавлено: $3"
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
          if [ "$os" = "Linux" ]; then
            sudo "${EDITOR:-nano}" "$rf"
          else
            mkdir -p "$cfg_dir"
            "${EDITOR:-nano}" "$rf"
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
      if command -v python3 >/dev/null 2>&1; then
        python3 - <<'PY'
import json, urllib.request, urllib.parse

base = "http://127.0.0.1:9090"
def get(path):
    with urllib.request.urlopen(base + path, timeout=4) as r:
        return json.loads(r.read().decode())

try:
    cfg = get("/configs")
    rules = get("/rules").get("rules", [])
    proxies = get("/proxies").get("proxies", {})
except Exception as e:
    print(f"API недоступен ({base}): {e}")
    raise SystemExit(0)

print(f"Режим: {cfg.get('mode')} | Правил: {len(rules)}")

main_group = "Зарубежные сайты" if "Зарубежные сайты" in proxies else "GLOBAL"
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
        mode="$(curl -fsS --max-time 3 http://127.0.0.1:9090/configs 2>/dev/null | grep -oE '"mode":"[^"]+"' | head -n1 | cut -d'"' -f4)"
        rules_cnt="$(curl -fsS --max-time 3 http://127.0.0.1:9090/rules 2>/dev/null | grep -o '"type":' | wc -l | tr -d ' ')"
        echo "Режим: ${mode:-unknown} | Правил: ${rules_cnt:-0}"
      fi
      ;;
    *)
      echo "Неизвестная команда: $1"
      _vpn_help
      return 1
      ;;
  esac
}

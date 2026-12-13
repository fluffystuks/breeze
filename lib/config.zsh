# mihomo-lite: subscription download, format detection, and config generation

_vpn_update_cfg() (
  umask 077
  local cfg_dir="$1"
  local new_url="${2:-}"
  local os
  os="$(uname -s)"
  _vpn_config_fs() {
    if [ "$os" = "Linux" ] && [ "$(id -u)" -ne 0 ]; then
      sudo "$@"
    else
      "$@"
    fi
  }
  local url_file="$cfg_dir/subscription.url"
  local cfg="$cfg_dir/config.yaml"
  local mihomo_bin
  mihomo_bin="$(_vpn_mihomo_bin)"
  local preset saved_mode api_secret new_preset="${3:-}"

  _vpn_config_fs mkdir -p -m 755 "$cfg_dir" || return 1
  local lock_dir="$cfg_dir/.update.lock"
  if ! _vpn_config_fs mkdir -m 700 "$lock_dir" 2>/dev/null; then
    local stale=0 lock_pid=""
    lock_pid="$(_vpn_config_fs cat "$lock_dir/pid" 2>/dev/null || true)"
    case "$lock_pid" in
      ''|*[!0-9]*)
        if [ -n "$(find "$lock_dir" -maxdepth 0 -mmin +2 2>/dev/null)" ]; then
          stale=1
        fi
        ;;
      *)
        # ps (unlike kill -0) also sees processes of other users, e.g. the root
        # systemd auto-update, so their lock is not treated as stale.
        if ! ps -p "$lock_pid" >/dev/null 2>&1; then
          stale=1
        fi
        ;;
    esac
    if [ "$stale" -eq 1 ]; then
      _vpn_config_fs rm -rf "$lock_dir" 2>/dev/null || true
    fi
    if [ "$stale" -ne 1 ] || ! _vpn_config_fs mkdir -m 700 "$lock_dir" 2>/dev/null; then
      echo "Не удалось получить блокировку обновления: $lock_dir" >&2
      return 1
    fi
  fi
  local work_dir="" keep_lock=0
  trap 'if [ -n "$work_dir" ]; then rm -rf "$work_dir"; fi; if [ "$keep_lock" -eq 0 ]; then _vpn_config_fs rm -rf "$lock_dir"; fi' EXIT
  trap 'exit 1' HUP INT TERM
  local self_pid
  self_pid="$(sh -c 'echo $PPID')"
  if [ "$os" = "Linux" ] && [ "$(id -u)" -ne 0 ]; then
    printf '%s\n' "$self_pid" | sudo tee "$lock_dir/pid" >/dev/null 2>&1 || true
  else
    printf '%s\n' "$self_pid" > "$lock_dir/pid" 2>/dev/null || true
  fi
  work_dir="$(mktemp -d /tmp/mihomo_update.XXXXXX)" || return 1
  preset="${new_preset:-$(_vpn_get_preset "$cfg_dir")}"
  saved_mode="$(_vpn_get_mode "$cfg_dir")"
  local url=""
  if [ -n "$new_url" ]; then
    url="$new_url"
  else
    url="$(_vpn_config_fs cat "$url_file" 2>/dev/null || true)"
    if [ -z "$url" ]; then
      echo "Не найден файл со ссылкой: $url_file"
      echo "Добавьте подписку командой: vpn add <URL>"
      return 1
    fi
  fi
  case "$url" in
    *$'\n'*|*$'\r'*) echo "Ошибка: ссылка должна занимать одну строку"; return 1 ;;
    http://*|https://*) ;;
    *) echo "Ошибка: укажите корректную ссылку http:// или https://"; return 1 ;;
  esac
  local curl_url
  curl_url="$(printf '%s' "$url" | sed 's/[\\"]/\\&/g')"

  api_secret="$(_vpn_ensure_secret "$cfg_dir")" || return 1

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
  local tmp_raw curl_timeout connect_timeout curl_rc=0
  tmp_raw="$work_dir/sub.txt"
  curl_timeout="${VPN_UPDATE_TIMEOUT:-20}"
  connect_timeout="$curl_timeout"
  [ "$connect_timeout" -gt 5 ] 2>/dev/null && connect_timeout=5
  local ok="0"
  if printf 'url = "%s"\n' "$curl_url" | curl -q -fsSL -K - --proto '=http,https' --proto-redir '=http,https' \
    -A "FlClashX/v0.5.0-pre.8 core/v1.19.34 Platform/macos" \
    -H "x-hwid: $hwid" \
    -H "x-device-os: $dev_os" \
    -H "x-ver-os: $ver_os" \
    -H "x-device-model: $model" \
    --connect-timeout "$connect_timeout" \
    --max-time "$curl_timeout" \
    -o "$tmp_raw"; then
    if grep -qE '^(proxies|proxy-providers):' "$tmp_raw"; then
      ok="1"
    fi
  else
    curl_rc=$?
  fi
  if [ "$ok" != "1" ] && [ "$curl_rc" -ne 6 ] && [ "$curl_rc" -ne 7 ] && [ "$curl_rc" -ne 28 ]; then
    for ua in "clash-verge/v2.0.0" "mihomo/1.19.35" "Happ/2.0" "v2rayN/6.60" "HiddifyNext/2.0.5"; do
      curl_rc=0
      if printf 'url = "%s"\n' "$curl_url" | curl -q -fsSL -K - --proto '=http,https' --proto-redir '=http,https' -A "$ua" --connect-timeout "$connect_timeout" --max-time "$curl_timeout" -o "$tmp_raw"; then
        if grep -qE '^(proxies|proxy-providers):' "$tmp_raw"; then
          ok="1"
          break
        fi
        if grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' "$tmp_raw" 2>/dev/null || base64 -d < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' || base64 -D < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://'; then
          break
        fi
      else
        curl_rc=$?
        if [ "$curl_rc" -eq 6 ] || [ "$curl_rc" -eq 7 ] || [ "$curl_rc" -eq 28 ]; then
          break
        fi
      fi
    done
  fi

  local tmp_new
  tmp_new="$work_dir/config.yaml"

  if [ "$ok" != "1" ]; then
    local is_uri="0"
    if grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' "$tmp_raw" 2>/dev/null; then
      is_uri="1"
    elif base64 -d < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://' || base64 -D < "$tmp_raw" 2>/dev/null | grep -qE '^(vless|vmess|trojan|ss|ssr|hy2|hysteria2|tuic)://'; then
      is_uri="1"
    fi

    if [ "$is_uri" != "1" ]; then
      echo "Ошибка: сервер не вернул ни Clash YAML, ни V2Ray/base64 подписку."
      return 1
    fi

    echo "Обнаружена V2Ray/base64 подписка — собираю конфиг (пресет: $preset)..."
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
    local normalized_yaml="$work_dir/provider.yaml"
    if ! awk '
      { sub(/\r$/, "") }
      /^---([ \t]+#.*|[ \t]*)$/ {
        if (started || ended) exit 1
        started = 1; next
      }
      /^\.\.\.([ \t]+#.*|[ \t]*)$/ { ended = 1; next }
      /^[ \t]*(#|$)/ { print; next }
      /^(---|\.\.\.)([ \t]|$)|^%/ { exit 1 }
      ended { exit 1 }
      { started = 1; print }
    ' "$tmp_raw" > "$normalized_yaml"; then
      echo "Ошибка: ожидается один YAML-документ с конфигурацией Mihomo." >&2
      return 1
    fi
    tmp_raw="$normalized_yaml"
    local has_ec="0" has_sniffer="0" has_ru="0" has_mode="0" has_tun="0" ru_target="DIRECT" strip_sections="0"
    grep -q '^external-controller:' "$tmp_raw" && has_ec="1"
    grep -q '^sniffer:' "$tmp_raw" && has_sniffer="1"
    grep -q '^mode:' "$tmp_raw" && has_mode="1"
    grep -qE "^(\"tun\"|'tun'|tun)[[:blank:]]*:" "$tmp_raw" && has_tun="1"
    grep -q 'DOMAIN-SUFFIX,ru,' "$tmp_raw" && has_ru="1"
    grep -q 'name: Российские сайты' "$tmp_raw" && ru_target="Российские сайты"
    if [ "$preset" = "smart-ru" ] || [ "$preset" = "custom" ]; then
      strip_sections="1"
    fi

    awk -v has_ec="$has_ec" -v has_sniffer="$has_sniffer" -v has_mode="$has_mode" \
        -v has_ru="$has_ru" -v ru_target="$ru_target" -v strip_sections="$strip_sections" \
        -v api_secret="$api_secret" -v saved_mode="$saved_mode" -v has_tun="$has_tun" '
      function print_extra() {
        print "secret: \"" api_secret "\""
        print "external-controller-unix: \"\""
        print "external-controller-pipe: \"\""
        print "external-controller-tls: \"\""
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
        in_sniffer = 0; in_skip = 0; in_cors = 0
        sniffer_done = 0; ec_done = 0; ru_done = 0
      }
      strip_sections == "1" && /^(proxy-groups|rule-providers|rules):/ {
        in_skip = 1; in_cors = 0; in_sniffer = 0; next
      }
      /^(external-controller-cors|external-controller-unix|external-controller-pipe|external-controller-tls):/ {
        in_cors = 1; in_skip = 0; in_sniffer = 0; next
      }
      /^[^ \t#]/ && !/^-([ \t]|$)/ { in_skip = 0; in_cors = 0; in_sniffer = 0 }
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
      # Preserve the provider settings while overriding the flags below.
      /^("tun"|\047tun\047|tun)[[:blank:]]*:/ {
        print "x-mihomo-lite-subscription-tun: &mihomo_lite_subscription_tun" substr($0, index($0, ":") + 1)
        next
      }
      /^sniffer:/ { in_sniffer = 1; print; next }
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
      END {
        print "tun:"
        if (has_tun == "1") print "  <<: *mihomo_lite_subscription_tun"
        print "  enable: true"
        print "  auto-route: true"
        if (has_tun == "0") print "  auto-detect-interface: true"
      }
    ' "$tmp_raw" > "$tmp_new" || return 1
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
    tmp_with_rules="$work_dir/rules.yaml"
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
    ' "$tmp_new" > "$tmp_with_rules" || return 1
    mv "$tmp_with_rules" "$tmp_new" || return 1
  fi

  echo "Проверяю конфиг через mihomo -t..."
  local test_cfg="$tmp_new" safe_paths="${SAFE_PATHS:-}"
  if [ "$ok" != "1" ]; then
    test_cfg="$work_dir/validate.yaml"
    sed "s|^    path: \./sub\.txt$|    path: $tmp_raw|" "$tmp_new" > "$test_cfg" || return 1
    safe_paths="${safe_paths:+$safe_paths:}$work_dir"
  fi
  if ! SAFE_PATHS="$safe_paths" "$mihomo_bin" -t -f "$test_cfg" -d "$cfg_dir"; then
    echo "Проверка не прошла! Старый конфиг и ссылка сохранены."
    return 1
  fi

  local name mode
  local -a changed=() pending=()
  [ "$ok" = "1" ] || pending+=(sub.txt)
  printf '%s\n' "$url" > "$work_dir/subscription.url" || return 1
  pending+=(subscription.url)
  if [ -n "$new_preset" ]; then
    printf '%s\n' "$new_preset" > "$work_dir/preset.txt" || return 1
    pending+=(preset.txt)
  fi
  for name in "${pending[@]}" config.yaml; do
    mode=600
    [ "$name" != "preset.txt" ] || mode=644
    _vpn_config_fs install -m "$mode" "$work_dir/$name" "$lock_dir/new.$name" || return 1
    if [ -f "$cfg_dir/$name" ]; then
      _vpn_config_fs install -m "$mode" "$cfg_dir/$name" "$lock_dir/old.$name" || return 1
    fi
  done
  if [ -f "$cfg" ]; then
    _vpn_config_fs install -m 600 "$cfg" "$lock_dir/config.yaml.bak" &&
      _vpn_config_fs mv -f "$lock_dir/config.yaml.bak" "$cfg.bak" || return 1
  fi

  _vpn_restore_update() {
    local file
    for file in "${changed[@]}"; do
      if _vpn_config_fs test -f "$lock_dir/old.$file"; then
        _vpn_config_fs mv -f "$lock_dir/old.$file" "$cfg_dir/$file" || keep_lock=1
      else
        _vpn_config_fs rm -f "$cfg_dir/$file" || keep_lock=1
      fi
    done
    if [ "$keep_lock" -eq 1 ]; then
      echo "Ошибка восстановления. Резервные копии сохранены в $lock_dir" >&2
    fi
  }
  trap '_vpn_restore_update; exit 1' HUP INT TERM
  for name in "${pending[@]}" config.yaml; do
    changed+=("$name")
    if ! _vpn_config_fs mv -f "$lock_dir/new.$name" "$cfg_dir/$name"; then
      _vpn_restore_update
      return 1
    fi
  done
  trap 'exit 1' HUP INT TERM
  [ -z "$new_url" ] || echo "Ссылка подписки сохранена в $url_file"
  echo "Конфиг обновлён успешно!"
)

_vpn_update_and_reload() {
  local cfg_dir="$1"
  _vpn_update_cfg "$@" || return 1
  if pgrep -x mihomo >/dev/null 2>&1; then
    _vpn_reload "$cfg_dir"
  fi
}

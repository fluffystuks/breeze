# mihomo-lite: subscription download, format detection, and config generation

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

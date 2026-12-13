# mihomo-lite: custom rule validation, IDN Punycode, and rule CLI commands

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

_vpn_cmd_rule() {
  local cfg_dir="$1"
  shift
  local os
  os="$(uname -s)"
  local rf="$cfg_dir/custom-rules.txt"
  case "${1:-list}" in
    add)
      if [ -z "${2:-}" ]; then
        echo "Примеры:"
        echo "  vpn rule add direct sberbank.ru"
        echo "  vpn rule add vpn chatgpt.com"
        echo "  vpn rule add block ads.example.com"
        echo "  vpn rule add \"DOMAIN-SUFFIX,example.com,DIRECT\""
        return 1
      fi
      local resolved_rule
      resolved_rule="$(_vpn_resolve_rule "$cfg_dir" "$2" "${3:-}")" || {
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
      local rule_line="$resolved_rule"
      # Do not glue the new rule to the last line if the file was saved without a trailing newline
      if [ -s "$rf" ] && [ -n "$(tail -c 1 "$rf" 2>/dev/null)" ]; then
        rule_line="
$resolved_rule"
      fi
      if [ "$os" = "Linux" ]; then
        printf '%s\n' "$rule_line" | sudo tee -a "$rf" >/dev/null
      else
        mkdir -p "$cfg_dir"
        printf '%s\n' "$rule_line" >> "$rf"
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
      if pgrep -x mihomo >/dev/null 2>&1; then _vpn_reload "$cfg_dir"; fi
      ;;
    rm|remove|del)
      if [ -z "${2:-}" ]; then
        echo "Использование: vpn rule rm <номер_строки|подстрока>"
        return 1
      fi
      if [ ! -s "$rf" ]; then
        echo "Кастомных правил нет ($rf)"
        return 1
      fi
      local tmp_rf
      tmp_rf="$(mktemp /tmp/mihomo_rfrm.XXXXXX)"
      case "$2" in
        *[!0-9]*)
          grep -vF "$2" "$rf" > "$tmp_rf" || true
          ;;
        *)
          awk -v n="$2" 'NR != n { print }' "$rf" > "$tmp_rf"
          ;;
      esac
      if cmp -s "$rf" "$tmp_rf"; then
        echo "Совпадений не найдено: $2"
        rm -f "$tmp_rf"
        return 1
      fi
      if [ "$os" = "Linux" ]; then
        sudo install -m 644 "$tmp_rf" "$rf"
      else
        install -m 644 "$tmp_rf" "$rf"
      fi
      rm -f "$tmp_rf"
      echo "Правило удалено"
      _vpn_update_cfg "$cfg_dir" || return 1
      if pgrep -x mihomo >/dev/null 2>&1; then _vpn_reload "$cfg_dir"; fi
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
        _vpn_update_cfg "$cfg_dir" || return 1
        if pgrep -x mihomo >/dev/null 2>&1; then _vpn_reload "$cfg_dir"; fi
      fi
      ;;
    apply)
      _vpn_update_cfg "$cfg_dir" || return 1
      if pgrep -x mihomo >/dev/null 2>&1; then _vpn_reload "$cfg_dir"; fi
      ;;
    list)
      if [ -s "$rf" ]; then
        nl -ba "$rf"
      else
        echo "Кастомных правил пока нет ($rf)"
      fi
      ;;
    *)
      echo "Неизвестная подкоманда: vpn rule $1"
      echo "Доступно: list, add, rm, edit, apply"
      return 1
      ;;
  esac
}

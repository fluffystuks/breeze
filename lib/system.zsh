# mihomo-lite: service lifecycle, status, doctor, autostart, autoupdate, upgrade, uninstall, help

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
  mihomo_bin="$(_vpn_mihomo_bin)"
  local preset sec
  preset="$(_vpn_get_preset "$cfg_dir")"
  sec="$(_vpn_get_secret "$cfg_dir")"

  echo "=== mihomo-lite doctor ==="
  local proc
  proc="$(ps -Ao pid,%cpu,rss,comm | awk '$4 ~ /(^|\/)mihomo$/ {printf "PID %s | CPU %s%% | RAM %.1f MB", $1, $2, $3/1024; exit}')"
  if [ -n "$proc" ]; then
    echo "[OK] Процесс: $proc"
  else
    echo "[FAIL] Процесс mihomo не запущен (выполните: vpn on)"
  fi

  if [ -f "$cfg_dir/config.yaml" ]; then
    local cfg_ok=0
    if [ -r "$cfg_dir/config.yaml" ]; then
      "$mihomo_bin" -t -f "$cfg_dir/config.yaml" -d "$cfg_dir" >/dev/null 2>&1 && cfg_ok=1
    else
      sudo "$mihomo_bin" -t -f "$cfg_dir/config.yaml" -d "$cfg_dir" >/dev/null 2>&1 && cfg_ok=1
    fi
    if [ "$cfg_ok" -eq 1 ]; then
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
  on [--no-update]            Обновить подписку и запустить VPN (mihomo TUN)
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
  update-check [on|off|status]         Автопроверка обновлений клиента при запуске
  tray [on|off|status|autostart]       Иконка в Menu Bar (macOS: статус, пауза, серверы)
  upgrade [client|core]                Обновить клиент mihomo-lite и ядро mihomo
  uninstall                            Полное удаление сервисов, конфигов и алиаса
  help                                 Показать эту справку
EOF
}

_vpn_client_version() {
  local vf="$_VPN_BASE_DIR/VERSION"
  if [ -f "$vf" ]; then
    tr -d ' \t\r\n' < "$vf"
  else
    echo "0.0.0"
  fi
}

_vpn_version_gt() {
  local a="${1#v}" b="${2#v}"
  [ -n "$a" ] && [ -n "$b" ] || return 1
  local a1 a2 a3 b1 b2 b3
  IFS='.' read -r a1 a2 a3 <<EOF
$a
EOF
  IFS='.' read -r b1 b2 b3 <<EOF
$b
EOF
  a1="${a1:-0}"; a2="${a2:-0}"; a3="${a3:-0}"
  b1="${b1:-0}"; b2="${b2:-0}"; b3="${b3:-0}"
  case "$a1$a2$a3$b1$b2$b3" in
    *[!0-9]*) return 1 ;;
  esac
  if [ "$a1" -ne "$b1" ]; then [ "$a1" -gt "$b1" ]; return $?; fi
  if [ "$a2" -ne "$b2" ]; then [ "$a2" -gt "$b2" ]; return $?; fi
  [ "$a3" -gt "$b3" ]
}

_vpn_update_check_enabled() {
  local cfg_dir="$1"
  [ ! -f "$cfg_dir/update-check.off" ]
}

_vpn_fetch_remote_version() {
  local timeout="${1:-3}"
  local raw
  raw="$(curl -fsSL --max-time "$timeout" "https://raw.githubusercontent.com/fluffystuks/mihomo-lite/main/VERSION" 2>/dev/null | tr -d ' \t\r\n')"
  [ -n "$raw" ] || return 1
  if printf '%s' "$raw" | grep -qE '^[0-9]+(\.[0-9]+){0,2}$'; then
    printf '%s\n' "$raw"
    return 0
  fi
  return 1
}

_vpn_write_update_state() {
  local cfg_dir="$1"
  local latest="$2"
  local state_file="$cfg_dir/client-update.state"
  local now prev_notified=""
  now="$(date +%s)"
  if [ -f "$state_file" ]; then
    prev_notified="$(sed -n 's/^notified_version=//p' "$state_file" | head -n1 | tr -d ' \t\r\n')"
  fi
  mkdir -p "$cfg_dir" 2>/dev/null || return 0
  printf 'checked_at=%s\nlatest_version=%s\nnotified_version=%s\n' "$now" "$latest" "$prev_notified" > "$state_file" 2>/dev/null || true
}

_vpn_client_update_hint() {
  local cfg_dir="$1"
  _vpn_update_check_enabled "$cfg_dir" || return 0
  local state_file="$cfg_dir/client-update.state"
  [ -f "$state_file" ] || return 0
  local latest cur
  latest="$(sed -n 's/^latest_version=//p' "$state_file" | head -n1 | tr -d ' \t\r\n')"
  cur="$(_vpn_client_version)"
  if [ -n "$latest" ] && _vpn_version_gt "$latest" "$cur"; then
    echo "Доступно обновление mihomo-lite: v$latest (текущая: v$cur) — выполните: vpn upgrade"
  fi
}

_vpn_check_and_prompt_update() {
  local os="$1"
  local cfg_dir="$2"
  _vpn_update_check_enabled "$cfg_dir" || return 0
  local latest="" cur=""
  if latest="$(_vpn_fetch_remote_version 3)"; then
    _vpn_write_update_state "$cfg_dir" "$latest"
  elif [ -f "$cfg_dir/client-update.state" ]; then
    latest="$(sed -n 's/^latest_version=//p' "$cfg_dir/client-update.state" | head -n1 | tr -d ' \t\r\n')"
  fi
  cur="$(_vpn_client_version)"
  if [ -n "$latest" ] && _vpn_version_gt "$latest" "$cur"; then
    echo "Доступно обновление mihomo-lite: v$latest (текущая: v$cur)"
    if [ -t 0 ]; then
      printf "Обновить сейчас? [y/N]: "
      local ans=""
      read -r ans
      case "$ans" in
        y|Y|yes|YES|д|Д|да|ДА)
          _vpn_cmd_upgrade "$os" "$cfg_dir" client
          ;;
      esac
    else
      echo "Выполните: vpn upgrade"
    fi
  fi
}

_vpn_startup_update_check() {
  local os="$1"
  local cfg_dir="$2"
  _vpn_update_check_enabled "$cfg_dir" || return 0
  local latest="" cur=""
  latest="$(_vpn_fetch_remote_version 5)" || return 0
  _vpn_write_update_state "$cfg_dir" "$latest"
  cur="$(_vpn_client_version)"
  _vpn_version_gt "$latest" "$cur" || return 0

  if [ "$os" = "Darwin" ]; then
    osascript -e 'tell application "Terminal"' \
      -e 'activate' \
      -e "do script \"source '${_VPN_SCRIPT_PATH}' && vpn update-check prompt\"" \
      -e 'end tell' >/dev/null 2>&1 || true
  else
    if [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; then
      local cmd="source '${_VPN_SCRIPT_PATH}' && vpn update-check prompt; printf '\nНажмите Enter для закрытия...'; read -r _"
      if command -v x-terminal-emulator >/dev/null 2>&1; then
        x-terminal-emulator -e bash -lc "$cmd" >/dev/null 2>&1 &
      elif command -v gnome-terminal >/dev/null 2>&1; then
        gnome-terminal -- bash -lc "$cmd" >/dev/null 2>&1 &
      elif command -v konsole >/dev/null 2>&1; then
        konsole -e bash -lc "$cmd" >/dev/null 2>&1 &
      elif command -v xfce4-terminal >/dev/null 2>&1; then
        xfce4-terminal -x bash -lc "$cmd" >/dev/null 2>&1 &
      elif command -v kitty >/dev/null 2>&1; then
        kitty bash -lc "$cmd" >/dev/null 2>&1 &
      elif command -v alacritty >/dev/null 2>&1; then
        alacritty -e bash -lc "$cmd" >/dev/null 2>&1 &
      elif command -v xterm >/dev/null 2>&1; then
        xterm -e bash -lc "$cmd" >/dev/null 2>&1 &
      fi
    fi
  fi
}

_vpn_install_update_check_autostart() {
  local os="$1"
  if [ "$os" = "Darwin" ]; then
    local agent="$HOME/Library/LaunchAgents/com.mihomo-lite.update-check.plist"
    mkdir -p "$HOME/Library/LaunchAgents"
    cat > "$agent" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.mihomo-lite.update-check</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/zsh</string>
    <string>-lc</string>
    <string>sleep 5; source '${_VPN_SCRIPT_PATH}' &amp;&amp; vpn update-check startup</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
EOF
  else
    local desk_dir="$HOME/.config/autostart"
    mkdir -p "$desk_dir"
    cat > "$desk_dir/mihomo-lite-update-check.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=mihomo-lite update check
Exec=/bin/bash -lc "sleep 5; source '${_VPN_SCRIPT_PATH}' && vpn update-check startup"
Terminal=false
X-GNOME-Autostart-enabled=true
EOF
  fi
}

_vpn_remove_update_check_autostart() {
  local os="$1"
  if [ "$os" = "Darwin" ]; then
    local agent="$HOME/Library/LaunchAgents/com.mihomo-lite.update-check.plist"
    launchctl unload "$agent" 2>/dev/null || true
    rm -f "$agent"
  else
    rm -f "$HOME/.config/autostart/mihomo-lite-update-check.desktop"
  fi
}

_vpn_cmd_update_check() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
  local sub="${1:-status}"
  case "$sub" in
    on)
      rm -f "$cfg_dir/update-check.off"
      echo "Автопроверка обновлений клиента: включена"
      ;;
    off)
      mkdir -p "$cfg_dir"
      : > "$cfg_dir/update-check.off"
      echo "Автопроверка обновлений клиента: выключена"
      ;;
    status)
      if _vpn_update_check_enabled "$cfg_dir"; then
        echo "Автопроверка обновлений клиента: включена"
      else
        echo "Автопроверка обновлений клиента: выключена"
      fi
      ;;
    prompt)
      _vpn_check_and_prompt_update "$os" "$cfg_dir"
      ;;
    startup)
      _vpn_startup_update_check "$os" "$cfg_dir"
      ;;
    *)
      echo "Использование: vpn update-check <on|off|status>"
      return 1
      ;;
  esac
}

_vpn_cmd_on() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
  local no_update=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --no-update|-n) no_update=1 ;;
    esac
    shift
  done
  if [ "$no_update" -eq 0 ] && [ -f "$cfg_dir/subscription.url" ]; then
    if ! VPN_UPDATE_TIMEOUT=5 _vpn_update_cfg "$cfg_dir"; then
      if [ -f "$cfg_dir/config.yaml" ]; then
        echo "Предупреждение: не удалось обновить подписку, запускаю с текущим конфигом" >&2
      else
        echo "Ошибка: не удалось обновить подписку и локальный конфиг не найден ($cfg_dir/config.yaml)" >&2
        return 1
      fi
    fi
  fi
  if [ ! -f "$cfg_dir/config.yaml" ]; then
    echo "Ошибка: конфиг не найден ($cfg_dir/config.yaml)"
    echo "Сначала добавьте подписку: vpn add <URL>"
    return 1
  fi
  if [ "$os" = "Darwin" ]; then
    if [ -f "$cfg_dir/autostart.off" ]; then
      sudo brew services run mihomo || return 1
    else
      sudo brew services start mihomo || return 1
    fi
  else
    sudo systemctl start mihomo || return 1
  fi
  local i=0 cfg_json="" api_ready=0 tun_json
  while [ $i -lt 6 ]; do
    if cfg_json="$(_vpn_curl_api "$cfg_dir" --max-time 1 "http://127.0.0.1:9090/configs" 2>/dev/null)"; then
      api_ready=1
      tun_json="$(printf '%s' "$cfg_json" | grep -oE '"tun"[[:space:]]*:[[:space:]]*\{[^}]*\}' || true)"
      if printf '%s' "$tun_json" | grep -qE '"enable"[[:space:]]*:[[:space:]]*true' &&
         printf '%s' "$tun_json" | grep -qE '"auto-route"[[:space:]]*:[[:space:]]*true'; then
        echo "VPN ON (mihomo TUN)"
        _vpn_check_and_prompt_update "$os" "$cfg_dir"
        return 0
      fi
    fi
    sleep 0.5
    i=$((i + 1))
  done
  if [ "$api_ready" -eq 1 ]; then
    echo "Ошибка: TUN или автоматическая маршрутизация выключены. Выполните vpn update и vpn restart." >&2
  else
    echo "Ошибка: mihomo не ответил на http://127.0.0.1:9090. Проверьте конфиг: mihomo -t -d $cfg_dir" >&2
  fi
  return 1
}

_vpn_cmd_off() {
  local os="$1"; shift
  local cfg_dir="${1:-}"
  if [ "$os" = "Darwin" ]; then
    local plist=""
    plist="$(_vpn_macos_plist)"
    if [ -n "$plist" ] && { [ -z "$cfg_dir" ] || [ ! -f "$cfg_dir/autostart.off" ]; }; then
      sudo launchctl bootout system "$plist" 2>/dev/null || sudo launchctl unload "$plist" 2>/dev/null || true
    else
      sudo brew services stop mihomo
    fi
  else
    sudo systemctl stop mihomo
  fi
  echo "VPN OFF"
}

_vpn_cmd_restart() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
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
}

_vpn_cmd_status() {
  local cfg_dir="$1"; shift
  local proc
  proc=$(ps -Ao pid,%cpu,rss,comm | awk '$4 ~ /(^|\/)mihomo$/ {printf "PID %s | CPU %s%% | RAM %.1f MB\n", $1, $2, $3/1024; exit}')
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
  _vpn_client_update_hint "$cfg_dir"
}

_vpn_cmd_autostart() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
  local sub="${1:-status}"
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
        _vpn_install_update_check_autostart "$os"
        if pgrep -x mihomo-tray >/dev/null 2>&1; then
          _vpn_cmd_tray "$os" "$cfg_dir" autostart on
        fi
        ;;
      off)
        mkdir -p "$cfg_dir"
        : > "$cfg_dir/autostart.off"
        if [ -n "$plist" ]; then
          sudo plutil -replace RunAtLoad -bool false "$plist" 2>/dev/null || true
          sudo plutil -replace KeepAlive -bool false "$plist" 2>/dev/null || true
        fi
        _vpn_remove_update_check_autostart "$os"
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
      on)     sudo systemctl enable mihomo && _vpn_install_update_check_autostart "$os" && echo "Автозапуск VPN включён (systemd)" ;;
      off)    sudo systemctl disable mihomo && _vpn_remove_update_check_autostart "$os" && echo "Автозапуск VPN выключен" ;;
      status) systemctl is-enabled mihomo 2>/dev/null || echo "disabled" ;;
      *)      echo "Использование: vpn autostart <on|off|status>"; return 1 ;;
    esac
  fi
}

_vpn_cmd_autoupdate() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
  local sub="${1:-status}"
  local hours_arg="${2:-}"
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
  _vpn_xml_escape() {
    printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g'
  }
  local script_path="${_VPN_SCRIPT_PATH:-$_VPN_BASE_DIR/vpn.zsh}"
  local log_file="$cfg_dir/autoupdate.log"
  local hours_file="$cfg_dir/autoupdate.hours"
  local cur_h="2"
  [ -s "$hours_file" ] && cur_h="$(tr -d ' \t\r\n' < "$hours_file")"
  if [ "$os" = "Darwin" ]; then
    local agent="$HOME/Library/LaunchAgents/com.mihomo-lite.autoupdate.plist"
    case "$sub" in
      on)
        local sec_interval=$((hours * 3600))
        local xml_script_path xml_log_file
        xml_script_path="$(_vpn_xml_escape "$script_path")"
        xml_log_file="$(_vpn_xml_escape "$log_file")"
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
    <string>source "\$1" &amp;&amp; if vpn update &gt;&gt; "\$2" 2&gt;&amp;1; then echo "[OK] \$(date '+%Y-%m-%d %H:%M:%S')" &gt;&gt; "\$2"; else echo "[ERROR] \$(date '+%Y-%m-%d %H:%M:%S') update failed" &gt;&gt; "\$2"; fi</string>
    <string>_</string>
    <string>$xml_script_path</string>
    <string>$xml_log_file</string>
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
        local service_dir="/etc/mihomo-lite"
        sudo systemctl stop mihomo-update.timer mihomo-update.service 2>/dev/null || true
        sudo install -d -o root -g root -m 755 "$service_dir" "$service_dir/lib" || return 1
        sudo install -o root -g root -m 644 "$_VPN_BASE_DIR/vpn.zsh" "$service_dir/vpn.zsh" || return 1
        local module
        for module in api presets config rules system; do
          sudo install -o root -g root -m 644 "$_VPN_BASE_DIR/lib/$module.zsh" "$service_dir/lib/$module.zsh" || return 1
        done
        sudo mkdir -p "$cfg_dir" || return 1
        printf '%s\n' "$hours" | sudo tee "$hours_file" >/dev/null || return 1
        sudo chmod 644 "$hours_file" || return 1
        sudo tee /etc/systemd/system/mihomo-update.service >/dev/null <<'EOF' || return 1
[Unit]
Description=mihomo-lite subscription auto-update
After=network-online.target

[Service]
Type=oneshot
Environment=PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
ExecStart=/bin/bash -c 'source /etc/mihomo-lite/vpn.zsh && vpn update'
EOF
        sudo tee /etc/systemd/system/mihomo-update.timer >/dev/null <<EOF || return 1
[Unit]
Description=Periodic mihomo-lite subscription update (every ${hours}h)

[Timer]
OnBootSec=5min
OnUnitActiveSec=${hours}h
Persistent=true

[Install]
WantedBy=timers.target
EOF
        sudo systemctl daemon-reload || return 1
        sudo systemctl enable --now mihomo-update.timer || return 1
        echo "Автообновление подписки включено: каждые $hours ч. (лог: journalctl -u mihomo-update.service)"
        ;;
      off)
        sudo systemctl disable --now mihomo-update.timer 2>/dev/null || true
        sudo systemctl stop mihomo-update.service 2>/dev/null || true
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
}

_vpn_cmd_tray() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
  if [ "$os" != "Darwin" ]; then
    echo "Иконка в трее сейчас поддерживается на macOS и Windows."
    return 1
  fi
  local sub="${1:-on}"
  local src="$_VPN_BASE_DIR/macos/tray.swift"
  local bin="$cfg_dir/mihomo-tray"
  local script_path="${_VPN_SCRIPT_PATH:-$_VPN_BASE_DIR/vpn.zsh}"
  local agent="$HOME/Library/LaunchAgents/com.mihomo-lite.tray.plist"

  _vpn_tray_build() {
    if [ ! -f "$src" ]; then
      echo "Ошибка: не найден исходник $src"
      return 1
    fi
    if [ ! -x "$bin" ] || [ "$src" -nt "$bin" ]; then
      if ! command -v swiftc >/dev/null 2>&1; then
        echo "Ошибка: для сборки иконки требуется swiftc (установите: xcode-select --install)"
        return 1
      fi
      mkdir -p "$cfg_dir"
      echo "Собираю нативную иконку Menu Bar (один раз)..."
      swiftc -O -framework Cocoa "$src" -o "$bin" || return 1
    fi
  }

  case "$sub" in
    on)
      _vpn_tray_build || return 1
      if pgrep -x mihomo-tray >/dev/null 2>&1; then
        echo "Иконка в Menu Bar уже запущена"
        return 0
      fi
      (nohup "$bin" --cfg-dir "$cfg_dir" --script "$script_path" >/dev/null 2>&1 &)
      echo "Иконка mihomo-lite запущена в Menu Bar"
      if [ ! -f "$cfg_dir/autostart.off" ] && [ -n "$(_vpn_macos_plist)" ] && [ ! -f "$agent" ]; then
        _vpn_cmd_tray "$os" "$cfg_dir" autostart on
      fi
      ;;
    off)
      if pkill -x mihomo-tray 2>/dev/null; then
        echo "Иконка в Menu Bar закрыта"
      else
        echo "Иконка в Menu Bar не запущена"
      fi
      ;;
    status)
      if pgrep -x mihomo-tray >/dev/null 2>&1; then
        echo "Иконка в Menu Bar: запущена (PID $(pgrep -x mihomo-tray | tr '\n' ' '))"
      else
        echo "Иконка в Menu Bar: не запущена (запустить: vpn tray on)"
      fi
      if [ -f "$agent" ]; then
        echo "Автозапуск иконки: включён"
      else
        echo "Автозапуск иконки: выключен (включить: vpn tray autostart on)"
      fi
      ;;
    autostart)
      local as_sub="${2:-status}"
      case "$as_sub" in
        on)
          _vpn_tray_build || return 1
          mkdir -p "$HOME/Library/LaunchAgents"
          local xml_bin xml_cfg_dir xml_script_path
          xml_bin="$(printf '%s' "$bin" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g')"
          xml_cfg_dir="$(printf '%s' "$cfg_dir" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g')"
          xml_script_path="$(printf '%s' "$script_path" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g')"
          cat > "$agent" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.mihomo-lite.tray</string>
  <key>ProgramArguments</key>
  <array>
    <string>$xml_bin</string>
    <string>--cfg-dir</string>
    <string>$xml_cfg_dir</string>
    <string>--script</string>
    <string>$xml_script_path</string>
  </array>
  <key>LimitLoadToSessionType</key><string>Aqua</string>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
</dict>
</plist>
EOF
          launchctl unload "$agent" 2>/dev/null || true
          launchctl load "$agent"
          echo "Автозапуск иконки Menu Bar включён"
          ;;
        off)
          launchctl unload "$agent" 2>/dev/null || true
          rm -f "$agent"
          echo "Автозапуск иконки Menu Bar выключен"
          ;;
        status)
          if [ -f "$agent" ]; then
            echo "Автозапуск иконки: включён"
          else
            echo "Автозапуск иконки: выключен (включить: vpn tray autostart on)"
          fi
          ;;
        *)
          echo "Использование: vpn tray autostart <on|off|status>"
          return 1
          ;;
      esac
      ;;
    *)
      echo "Использование: vpn tray <on|off|status|autostart [on|off|status]>"
      return 1
      ;;
  esac
}

_vpn_upgrade_client() {
  local os="$1" cfg_dir="$2"
  if [ ! -d "$_VPN_BASE_DIR/.git" ] || ! command -v git >/dev/null 2>&1; then
    echo "Пропуск обновления клиента: $_VPN_BASE_DIR не является git-репозиторием" >&2
    return 1
  fi
  local old_ver new_ver old_rev new_rev
  old_ver="$(_vpn_client_version)"
  old_rev="$(git -C "$_VPN_BASE_DIR" rev-parse HEAD 2>/dev/null || true)"
  echo "Обновляю клиент mihomo-lite (текущая: v$old_ver)..."
  if ! git -C "$_VPN_BASE_DIR" pull --ff-only; then
    echo "Не удалось обновить клиент через git pull --ff-only (возможно, есть локальные изменения в $_VPN_BASE_DIR)" >&2
    return 1
  fi
  new_ver="$(_vpn_client_version)"
  new_rev="$(git -C "$_VPN_BASE_DIR" rev-parse HEAD 2>/dev/null || true)"
  _VPN_LOADED=0
  _vpn_load_modules >/dev/null 2>&1 || true
  if [ "$old_rev" != "$new_rev" ]; then
    if [ "$old_ver" != "$new_ver" ]; then
      echo "Клиент mihomo-lite обновлён: v$old_ver -> v$new_ver"
    else
      echo "Клиент mihomo-lite обновлён (v$new_ver)"
    fi
    if [ "$os" = "Linux" ] && [ -d "/etc/mihomo-lite" ]; then
      echo "Обновляю системную копию скриптов в /etc/mihomo-lite..."
      sudo install -d -o root -g root -m 755 /etc/mihomo-lite /etc/mihomo-lite/lib || true
      sudo install -o root -g root -m 644 "$_VPN_BASE_DIR/vpn.zsh" /etc/mihomo-lite/vpn.zsh || true
      local module
      for module in api presets config rules system; do
        sudo install -o root -g root -m 644 "$_VPN_BASE_DIR/lib/$module.zsh" "/etc/mihomo-lite/lib/$module.zsh" || true
      done
    fi
    if [ "$os" = "Darwin" ] && pgrep -x mihomo-tray >/dev/null 2>&1; then
      local src="$_VPN_BASE_DIR/macos/tray.swift"
      local bin="$cfg_dir/mihomo-tray"
      local script_path="${_VPN_SCRIPT_PATH:-$_VPN_BASE_DIR/vpn.zsh}"
      if [ -f "$src" ] && [ "$src" -nt "$bin" ] && command -v swiftc >/dev/null 2>&1; then
        echo "Пересобираю и перезапускаю иконку Menu Bar..."
        if swiftc -O -framework Cocoa "$src" -o "$bin.new"; then
          mv "$bin.new" "$bin"
          pkill -x mihomo-tray 2>/dev/null || true
          # Wait for the old instance to release its single-instance lock
          local w=0
          while pgrep -x mihomo-tray >/dev/null 2>&1 && [ $w -lt 30 ]; do
            sleep 0.1
            w=$((w + 1))
          done
          (nohup "$bin" --cfg-dir "$cfg_dir" --script "$script_path" >/dev/null 2>&1 &)
        else
          rm -f "$bin.new"
          echo "Предупреждение: не удалось пересобрать иконку Menu Bar" >&2
        fi
      fi
    fi
  else
    echo "У вас уже установлена последняя версия mihomo-lite (v$new_ver)"
  fi
  return 0
}

_vpn_cmd_upgrade() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
  local target="${1:-all}"
  case "$target" in
    all|client|core) ;;
    *)
      echo "Использование: vpn upgrade [client|core]"
      return 1
      ;;
  esac
  local rc=0
  if [ "$target" = "all" ] || [ "$target" = "client" ]; then
    _vpn_upgrade_client "$os" "$cfg_dir" || rc=1
  fi
  if [ "$target" = "client" ]; then
    return $rc
  fi
  if [ "$os" = "Darwin" ]; then
    echo "Обновляю mihomo через Homebrew..."
    brew upgrade mihomo || rc=1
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
      return $rc
    fi
    local asset_name="mihomo-${asset_arch}-${tag}.gz"
    dl_url="https://github.com/MetaCubeX/mihomo/releases/download/${tag}/${asset_name}"
    tmp_gz="$(mktemp /tmp/mihomo.XXXXXX.gz)"
    echo "Скачиваю mihomo $tag..."
    curl -fsSL "$dl_url" -o "$tmp_gz" || { rm -f "$tmp_gz"; return 1; }
    local expected_sha="" actual_sha=""
    expected_sha="$(curl -fsSL -H "User-Agent: mihomo-lite" "https://api.github.com/repos/MetaCubeX/mihomo/releases/tags/${tag}" 2>/dev/null | awk -v asset="$asset_name" '
      index($0, "\"name\": \"" asset "\"") > 0 { found = 1; next }
      found && /"name"[[:space:]]*:/ { found = 0 }
      found && /"digest"[[:space:]]*:[[:space:]]*"sha256:[0-9a-fA-F]{64}"/ {
        sub(/^.*sha256:/, "")
        sub(/".*$/, "")
        print tolower($0)
        exit
      }
    ' || true)"
    if [ -n "$expected_sha" ]; then
      if command -v sha256sum >/dev/null 2>&1; then
        actual_sha="$(sha256sum "$tmp_gz" | awk '{print tolower($1)}')"
      elif command -v shasum >/dev/null 2>&1; then
        actual_sha="$(shasum -a 256 "$tmp_gz" | awk '{print tolower($1)}')"
      fi
      if [ -n "$actual_sha" ] && [ "$actual_sha" != "$expected_sha" ]; then
        echo "Ошибка: не совпала контрольная сумма SHA-256 для $asset_name!"
        rm -f "$tmp_gz"
        return 1
      fi
    else
      echo "Предупреждение: не удалось получить SHA-256 из GitHub API, пропускаю проверку хеша"
    fi
    gzip -t "$tmp_gz" || { echo "Ошибка: архив повреждён"; rm -f "$tmp_gz"; return 1; }
    gzip -d "$tmp_gz" || { echo "Ошибка: не удалось распаковать архив"; rm -f "$tmp_gz" "${tmp_gz%.gz}"; return 1; }
    chmod +x "${tmp_gz%.gz}"
    "${tmp_gz%.gz}" -v >/dev/null 2>&1 || { echo "Ошибка: бинарник не запускается"; rm -f "${tmp_gz%.gz}"; return 1; }
    if ! sudo install -m 755 "${tmp_gz%.gz}" /usr/local/bin/mihomo; then
      echo "Ошибка: не удалось установить /usr/local/bin/mihomo"
      rm -f "${tmp_gz%.gz}"
      return 1
    fi
    rm -f "${tmp_gz%.gz}"
    echo "mihomo обновлён до $tag"
    pgrep -x mihomo >/dev/null 2>&1 && sudo systemctl restart mihomo
  fi
  return $rc
}

_vpn_cmd_uninstall() {
  local os="$1"; shift
  local cfg_dir="$1"; shift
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
    pkill -x mihomo-tray 2>/dev/null || true
    launchctl unload "$HOME/Library/LaunchAgents/com.mihomo-lite.tray.plist" 2>/dev/null || true
    rm -f "$HOME/Library/LaunchAgents/com.mihomo-lite.tray.plist"
    _vpn_remove_update_check_autostart "$os"
    rm -rf "$cfg_dir"
  else
    sudo systemctl disable --now mihomo 2>/dev/null || true
    sudo systemctl disable --now mihomo-update.timer 2>/dev/null || true
    sudo systemctl stop mihomo-update.service 2>/dev/null || true
    sudo rm -f /etc/systemd/system/mihomo.service /etc/systemd/system/mihomo-update.service /etc/systemd/system/mihomo-update.timer
    sudo systemctl daemon-reload
    _vpn_remove_update_check_autostart "$os"
    sudo rm -rf /etc/mihomo-lite
    sudo rm -rf "$cfg_dir"
  fi
  local rc
  for rc in "$HOME/.zshrc" "$HOME/.bashrc"; do
    if [ -f "$rc" ] && grep -qF -e "mihomo-lite/vpn.zsh" -e "$_VPN_BASE_DIR/vpn.zsh" "$rc"; then
      local tmp_rc
      tmp_rc="$(mktemp /tmp/mihomo_rc.XXXXXX)"
      grep -vF -e "mihomo-lite/vpn.zsh" -e "$_VPN_BASE_DIR/vpn.zsh" "$rc" > "$tmp_rc"
      cat "$tmp_rc" > "$rc" && rm -f "$tmp_rc"
      echo "Удалена строка подключения из $rc"
    fi
  done
  echo "mihomo-lite удалён. Бинарник mihomo (если больше не нужен) можно удалить вручную."
}


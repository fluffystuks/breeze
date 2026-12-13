# mihomo-lite: API auth, reload, ping, node selection, live trace

# launchd agents and the tray run with a minimal PATH (/usr/bin:/bin:...), so
# fall back to the well-known Homebrew/Linux locations instead of one hardcoded path.
_vpn_mihomo_bin() {
  local p
  p="$(command -v mihomo 2>/dev/null || true)"
  if [ -n "$p" ]; then
    printf '%s\n' "$p"
    return 0
  fi
  for p in /opt/homebrew/bin/mihomo /usr/local/bin/mihomo /usr/bin/mihomo; do
    if [ -x "$p" ]; then
      printf '%s\n' "$p"
      return 0
    fi
  done
  echo "mihomo"
}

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

_vpn_ensure_secret() (
  umask 077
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
  local tok
  tok="$(_vpn_get_secret "$cfg_dir")"
  if [ -z "$tok" ] && command -v openssl >/dev/null 2>&1; then
    tok="$(openssl rand -hex 16 2>/dev/null || true)"
  fi
  if [ -z "$tok" ] && [ -r /dev/urandom ]; then
    tok="$(LC_ALL=C tr -dc 'a-f0-9' < /dev/urandom 2>/dev/null | head -c 32 || true)"
  fi
  [ -z "$tok" ] && tok="mh$(date +%s)$$"

  if [ "$os" = "Linux" ]; then
    local token_file
    token_file="$(mktemp /tmp/mihomo_secret.XXXXXX)" || return 1
    trap 'rm -f "$token_file"' EXIT
    printf '%s\n' "$tok" > "$token_file" || return 1
    if [ "$(id -u)" -eq 0 ]; then
      install -m 600 "$token_file" "$sf" || return 1
    else
      sudo install -m 600 -o "$(id -u)" -g "$(id -g)" "$token_file" "$sf" || return 1
    fi
  else
    mkdir -p "$cfg_dir" || return 1
    printf '%s\n' "$tok" > "$sf" && chmod 600 "$sf" || return 1
  fi
  printf '%s' "$tok"
)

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
  rss_kb="$(ps -Ao rss,comm | awk '$2 ~ /(^|\/)mihomo$/ {print $1; exit}')"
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
    # stdin is occupied by this heredoc script, so read the answer from the terminal
    try:
        with open("/dev/tty", "r+") as tty:
            tty.write("Выберите номер или имя (Enter — отмена): ")
            tty.flush()
            pick = tty.readline().strip()
    except (OSError, EOFError):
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
try:
    put(f"/proxies/{q}", {"name": chosen})
except Exception as e:
    print(f"Не удалось переключить сервер: {e}")
    raise SystemExit(1)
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

# Lightweight mihomo VPN (TUN mode) for macOS and Linux (zsh/bash)
vpn() {
  local os
  os="$(uname -s)"
  local cfg_dir="/opt/homebrew/etc/mihomo"
  if [ "$os" = "Darwin" ] && [ ! -d "/opt/homebrew" ]; then
    cfg_dir="/usr/local/etc/mihomo"
  elif [ "$os" = "Linux" ]; then
    cfg_dir="/etc/mihomo"
  fi

  case "$1" in
    on)
      if [ "$os" = "Darwin" ]; then
        sudo brew services start mihomo
      else
        sudo systemctl start mihomo
      fi
      echo "VPN ON (mihomo TUN)"
      ;;
    off)
      if [ "$os" = "Darwin" ]; then
        sudo brew services stop mihomo
      else
        sudo systemctl stop mihomo
      fi
      echo "VPN OFF"
      ;;
    add)
      if [ -z "$2" ]; then
        echo "Использование: vpn add <ссылка_на_подписку>"
        return 1
      fi
      if [ "$os" = "Linux" ]; then
        sudo python3 "$cfg_dir/update.py" add "$2" || return 1
      else
        python3 "$cfg_dir/update.py" add "$2" || return 1
      fi
      if pgrep -x mihomo >/dev/null 2>&1; then
        curl -s -X PUT "http://127.0.0.1:9090/configs?force=true" -d "{\"path\":\"$cfg_dir/config.yaml\"}" >/dev/null && echo "mihomo перезагружен с новым конфигом"
      else
        echo "Подписка добавлена. Запустите VPN: vpn on"
      fi
      ;;
    update)
      if [ "$os" = "Linux" ]; then
        sudo python3 "$cfg_dir/update.py" || return 1
      else
        python3 "$cfg_dir/update.py" || return 1
      fi
      if pgrep -x mihomo >/dev/null 2>&1; then
        curl -s -X PUT "http://127.0.0.1:9090/configs?force=true" -d "{\"path\":\"$cfg_dir/config.yaml\"}" >/dev/null && echo "mihomo перезагружен с новым конфигом"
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
    status|*)
      local proc
      proc=$(ps -Ao pid,%cpu,rss,comm | awk '/[m]ihomo/ {printf "PID %s | CPU %s%% | RAM %.1f MB\n", $1, $2, $3/1024}')
      if [ -z "$proc" ]; then
        echo "mihomo: stopped"
        return 1
      fi
      echo "$proc"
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
      ;;
  esac
}

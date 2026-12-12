# mihomo-lite

Лёгкий VPN на базе чистого ядра **mihomo** для **macOS**, **Linux** и **Windows** (без тяжёлого GUI на Flutter/Electron), с режимом `TUN` и управлением из терминала.

## Что даёт
* Потребление ~100–130 MB RAM и ~0–1% CPU в простое
* Полный перехват системного трафика (`TUN`), включая терминал (`Ghostty`, `curl`, `git`, `ssh` и т.д.)
* Автоматическая оптимизация скачиваемых подписок (`find-process-mode: off`, `sniffer: false`, `geodata-loader: memconservative`)
* Проверка конфига через `mihomo -t` перед обновлением (рабочий конфиг не сломается, если подписка отдала ошибку)

---

## Установка

### macOS и Linux
```bash
git clone https://github.com/fluffystuks/mihomo-lite.git ~/Developments/mihomo-lite
cd ~/Developments/mihomo-lite
chmod +x install.sh
./install.sh
source ~/.zshrc   # или source ~/.bashrc на Linux
```
*На macOS `mihomo` ставится через Homebrew автоматически. На Linux предварительно установите бинарник `mihomo` в `/usr/local/bin/mihomo` с [GitHub Releases](https://github.com/MetaCubeX/mihomo/releases) — `install.sh` сам настроит `systemd`-сервис `mihomo.service`.*

### Windows (PowerShell)
1. Скачайте `mihomo.exe` с [GitHub Releases](https://github.com/MetaCubeX/mihomo/releases) и положите в `%LOCALAPPDATA%\mihomo\mihomo.exe` (или в `PATH`).
2. Установите скрипты:
```powershell
git clone https://github.com/fluffystuks/mihomo-lite.git "$HOME\Developments\mihomo-lite"
cd "$HOME\Developments\mihomo-lite"
.\windows\install.ps1
. $PROFILE
```

---

## Использование

* `vpn add <URL>` — сохранить ссылку на подписку, скачать конфиг, оптимизировать и применить
* `vpn update` — обновить конфиг по сохранённой ссылке
* `vpn on` — запустить `mihomo` в режиме `TUN`
* `vpn off` — остановить VPN
* `vpn status` — показать PID, RAM, режим, количество правил, активный сервер и живой пинг
* `vpn ui` — открыть локальный веб-дашборд (`http://127.0.0.1:9090/ui`) для переключения серверов и замера пинга


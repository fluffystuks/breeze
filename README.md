# mihomo-lite

Лёгкий VPN на базе чистого ядра **mihomo** для **macOS**, **Linux** и **Windows** (без тяжёлого GUI на Flutter/Electron), с режимом `TUN` и управлением из терминала.

## Что даёт
* **Никаких лишних зависимостей** (не нужен Python, Node.js и т.д.) — работает сразу в стандартном терминале / PowerShell
* Потребление ~100–130 MB RAM и ~0–1% CPU в простое
* Полный перехват системного трафика (`TUN`), включая терминал (`Ghostty`, `curl`, `git`, `ssh` и т.д.)
* Автоматическая оптимизация скачиваемых подписок (`find-process-mode: off`, `geodata-loader: memconservative`, включённый `sniffer` для TLS/HTTP/QUIC и прямое подключение для `.ru`/`.su`/`.рф`)
* Проверка конфига через `mihomo -t` перед обновлением (рабочий конфиг не сломается, если подписка отдала ошибку)

---

## Установка

### macOS
```bash
git clone https://github.com/fluffystuks/mihomo-lite.git ~/Developments/mihomo-lite
cd ~/Developments/mihomo-lite
chmod +x install.sh
./install.sh
source ~/.zshrc
```

### Linux
```bash
git clone https://github.com/fluffystuks/mihomo-lite.git ~/mihomo-lite
cd ~/mihomo-lite
chmod +x install.sh
./install.sh
source ~/.bashrc
```
*Скрипт сам скачает последний бинарник `mihomo` с GitHub и настроит `systemd`-сервис `mihomo.service`.*

### Windows (PowerShell)
```powershell
git clone https://github.com/fluffystuks/mihomo-lite.git "$HOME\Developments\mihomo-lite"
cd "$HOME\Developments\mihomo-lite"
.\windows\install.ps1
. $PROFILE
```
*Скрипт сам скачает нужный `mihomo.exe` (`mihomo-windows-amd64-compatible-v*.zip` или `arm64`) с GitHub Releases.*

---

## Использование

* `vpn add <URL>` — сохранить ссылку на подписку, скачать конфиг, оптимизировать и применить
* `vpn update` — обновить конфиг по сохранённой ссылке
* `vpn on` / `vpn off` / `vpn restart` — запустить, остановить или перезапустить `mihomo` в режиме `TUN`
* `vpn status` — показать PID, RAM, режим, количество правил, активный сервер и живой пинг
* `vpn rule add "<ПРАВИЛО>"` — добавить своё правило маршрутизации (с автоматическим откатом при ошибке)
* `vpn rule rm <номер|текст>` — удалить правило по номеру строки или подстроке
* `vpn rule list` / `vpn rule edit` / `vpn rule apply` — посмотреть, отредактировать или применить свои правила
* `vpn ui` — открыть локальный веб-дашборд (`http://127.0.0.1:9090/ui`) для переключения серверов и замера пинга
* `vpn help` — показать справку по командам


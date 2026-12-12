# mihomo-lite

Лёгкий VPN на базе чистого ядра **mihomo** для **macOS**, **Linux** и **Windows** (без тяжёлого GUI на Flutter/Electron), с режимом `TUN`, пресетами правил и управлением прямо из терминала.

## Что даёт
* **Никаких лишних зависимостей** — работает сразу в стандартном терминале / PowerShell
* Потребление ~100–130 MB RAM и ~0–1% CPU в простое
* Полный перехват системного трафика (`TUN`), включая терминал (`Ghostty`, `curl`, `git`, `ssh` и т.д.)
* Поддержка **Clash YAML** и **V2Ray / Happ / base64** подписок
* **Пресеты правил на выбор** (`smart-ru`, `custom`, `provider`) + автоматический `sniffer` (TLS/HTTP/QUIC) и проверка конфига через `mihomo -t` с откатом при ошибке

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

## Пресеты правил

При первом `vpn add <URL>` (или в любой момент через `vpn preset <имя>`) можно выбрать один из 3 режимов:

* **`smart-ru`** — готовый умный пресет: отдельные группы **Зарубежные сайты**, **Российские сайты** (`.ru`/`.su`/`.рф` напрямую), **📺 YouTube**, **Discord**, **Telegram**, **AI**, **🎮 Игры**, **🧲 Торрент** на базе лёгких `.mrs`-списков. Работает даже с простыми V2Ray/Happ-подписками.
* **`custom`** — чистая база под свои правила (локальная сеть и пуши напрямую, остальное через VPN) — добавляйте нужные сайты и IP сами.
* **`provider`** — оставляет группы и правила из самой Clash-подписки (+ включает `sniffer` и прямое подключение для `.ru`).

Поверх **любого** пресета работают ваши кастомные правила (`custom-rules.txt`) — они не стираются при `vpn update`.

---

## Использование

### Основное
* `vpn add <URL>` — сохранить подписку, выбрать пресет и применить конфиг
* `vpn update` — обновить подписку по сохранённой ссылке
* `vpn on` / `vpn off` / `vpn restart` — запустить, остановить или перезапустить `mihomo` (TUN)
* `vpn status` — PID, RAM/CPU, режим, пресет, активный сервер и пинг
* `vpn ui` — открыть веб-панель (`http://127.0.0.1:9090/ui`)

### Управление в терминале
* `vpn ping [группа]` — пропинговать все сервера и вывести от быстрого к медленному
* `vpn use [номер|имя] [группа]` — переключить сервер прямо в консоли (интерактивно или по имени/номеру)
* `vpn mode [rule|global|direct]` — показать или мгновенно переключить режим
* `vpn trace [N]` (или `vpn logs`) — последние соединения (`хост -> правило -> маршрут`)
* `vpn doctor` — быстрая диагностика процесса, конфига, TUN, sniffer и доступности сайтов

### Пресеты и свои правила
* `vpn preset [smart-ru|custom|provider]` — посмотреть или сменить пресет правил
* `vpn rule add <куда> <домен|IP>` — простое добавление маршрута (например: `vpn rule add direct sberbank.ru`, `vpn rule add vpn chatgpt.com`, `vpn rule add block ads.example.com`, `vpn rule add ai claude.ai`)
* `vpn rule add "<сырое правило>"` — добавить правило в полном формате Clash (например `"DOMAIN-SUFFIX,example.com,DIRECT"`)
* `vpn rule list` / `vpn rule rm <номер|текст>` — список и удаление правил
* `vpn rule edit` / `vpn rule apply` — редактирование `custom-rules.txt` (с автоприменением и проверкой `mihomo -t`)

### Система и автодополнение
* `vpn autostart [on|off|status]` — автозапуск VPN при старте системы (`launchd` / `systemd` / Task Scheduler)
* `vpn autoupdate [on [часы]|off|status]` — автообновление подписки (по умолчанию каждые **2 часа**; можно указать свой интервал, например `vpn autoupdate on 6` или `vpn autoupdate 4`)
* `vpn tray [on|off|status|autostart]` — иконка в системном трее / Menu Bar (**Windows** и **macOS**): цветной индикатор статуса (зелёный / жёлтый / серый), мгновенная пауза (`direct`), выбор основного сервера с пингом, смена режима, Web UI, обновление подписки и `vpn off`
* `vpn upgrade` — обновить ядро `mihomo` до последнего релиза
* `vpn uninstall` — полное удаление сервисов, конфигов и строки из профиля оболочки
* Поддерживается автодополнение команд по `Tab` (zsh, bash, PowerShell)
* `vpn help` — полная справка по командам

---

## Безопасность и полезные заметки

* **Защита локального API:** автоматически генерируется случайный токен `api.secret` (`chmod 600`) и отключается сторонний CORS — сайты в браузере не имеют доступа к `127.0.0.1:9090`, а `vpn ui` подставляет токен автоматически.
* **Автообновление в Linux:** после обновления проекта заново выполните `vpn autoupdate on <часы>`, если таймер уже настроен. Команда заменяет старый юнит и копирует скрипты в `/etc/mihomo-lite` с владельцем `root`. Журнал обновлений доступен через `journalctl -u mihomo-update.service`.
* **Лимит устройств у провайдера (HWID):** некоторые VPN-провайдеры привязывают подписку к `x-hwid` устройства — каждая ОС/машина занимает отдельный слот в лимите подписки.
* **Запуск `vpn on` / `vpn off` на macOS без ввода пароля (по желанию):**
  ```bash
  echo "$USER ALL=(ALL) NOPASSWD: /opt/homebrew/bin/brew services * mihomo" | sudo tee /etc/sudoers.d/mihomo-lite && sudo chmod 440 /etc/sudoers.d/mihomo-lite
  ```

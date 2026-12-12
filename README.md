# mihomo-lite

Лёгкая настройка VPN на базе чистого ядра **mihomo** для macOS (без тяжёлого GUI на Flutter/Electron) с режимом `TUN` и управлением из терминала.

## Что даёт
* Потребление ~100–130 MB RAM и ~0–1% CPU в простое
* Полный перехват системного трафика (`TUN`), включая терминал (`Ghostty`, `curl`, `git`, `ssh` и т.д.)
* Автоматическая оптимизация скачиваемых подписок (`find-process-mode: off`, `sniffer: false`, `geodata-loader: memconservative`)
* Проверка конфига через `mihomo -t` перед обновлением (рабочий конфиг не сломается, если подписка отдала ошибку)

## Установка

```bash
git clone <URL_РЕПОЗИТОРИЯ> ~/Developments/mihomo-lite
cd ~/Developments/mihomo-lite
chmod +x install.sh
./install.sh
source ~/.zshrc
```

## Использование

* `vpn add <URL>` — сохранить ссылку на подписку, скачать конфиг, оптимизировать и применить
* `vpn update` — обновить конфиг по сохранённой ссылке
* `vpn on` — запустить `mihomo` в режиме `TUN`
* `vpn off` — остановить VPN
* `vpn status` — показать PID, CPU, RAM, режим, количество правил, активный сервер и живой пинг
* `vpn ui` — открыть локальный веб-дашборд (`http://127.0.0.1:9090/ui`) для переключения серверов и замера пинга

## Приватность
Файлы `subscription.url`, `config.yaml`, `config.yaml.bak` и логи добавлены в `.gitignore` и никогда не попадают в репозиторий.

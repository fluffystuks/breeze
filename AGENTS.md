# AGENTS.md — mihomo-lite

Краткий ориентир по репозиторию для AI-агентов.

## Архитектура проекта

`mihomo-lite` — лёгкий кроссплатформенный VPN-клиент (режим `TUN`) на базе ядра `mihomo` без внешних зависимостей. Кодовая база имеет зеркальную модульную структуру для Unix и Windows:

| Назначение | macOS / Linux | Windows |
| --- | --- | --- |
| Точка входа CLI + автодополнение | `vpn.zsh` | `windows/vpn.ps1` |
| API ядра (`127.0.0.1:9090`), пинг, смена нод | `lib/api.zsh` | `windows/lib/api.ps1` |
| Загрузка подписки и генерация `config.yaml` | `lib/config.zsh` | `windows/lib/config.ps1` |
| Пресеты маршрутизации (`smart-ru`, `custom`, `provider`) | `lib/presets.zsh` | `windows/lib/presets.ps1` |
| Пользовательские правила (`custom-rules.txt`) | `lib/rules.zsh` | `windows/lib/rules.ps1` |
| Жизненный цикл (`on/off/status/doctor/autostart/autoupdate/tray/upgrade`) | `lib/system.zsh` | `windows/lib/system.ps1` |
| Системный трей / Menu Bar | `macos/tray.swift` | `windows/tray.ps1` + `windows/Launcher.cs` |
| Установщик | `install.sh` | `windows/install.ps1` |
| Версия клиента (semver) | `VERSION` | `VERSION` |

## Обязательные правила

1. **Кроссплатформенный паритет:**
   - Любую новую команду, флаг, автодополнение, настройку или пункт трея добавляйте симметрично в Unix (`vpn.zsh`, `lib/*.zsh`, `macos/tray.swift`) и Windows (`windows/vpn.ps1`, `windows/lib/*.ps1`, `windows/tray.ps1`).
   - При изменении CLI-команд или флагов обновляйте справку (`_vpn_help` / `Show-VpnHelp`) и `README.md`.

2. **Совместимость оболочек и zero dependencies:**
   - `vpn.zsh` и все `lib/*.zsh` должны оставаться совместимыми одновременно с **zsh** и **bash** (не используйте zsh-специфичный синтаксис без проверки `ZSH_VERSION`).
   - Не добавляйте внешние пакетные зависимости: только штатные утилиты ОС (`curl`, `awk`, `sed`, `git`, опционально `python3` на Unix, `swiftc` на macOS; PowerShell 5.1+ и системный `csc.exe` на Windows).
   - **Кодировки в PowerShell 5.1:** исходники `windows/**/*.ps1` храните в **UTF-8 с BOM** (иначе Windows PowerShell 5.1 ломает кириллицу и эмодзи), а пользовательские/генерируемые файлы (`config.yaml`, `custom-rules.txt`, `api.secret`, `mode.txt` и т.д.) читайте и пишите в **UTF-8 без BOM** через `[System.IO.File]` (избегайте `Add-Content`/`Get-Content` без явного UTF-8).

3. **Хранение данных пользователя:**
   - Все конфиги и runtime-файлы лежат в `cfg_dir` (`/opt/homebrew/etc/mihomo`, `/usr/local/etc/mihomo`, `/etc/mihomo` или `%LOCALAPPDATA%\mihomo`), а не в корне репозитория:
     `subscription.url`, `config.yaml`, `sub.txt`, `api.secret`, `preset.txt`, `mode.txt`, `custom-rules.txt`, `autostart.off`, `autoupdate.log`, `autoupdate.hours`, `client-update.state`, `mihomo-tray`, `mihomo-lite-launcher.exe`.

4. **Поведение при запуске VPN (`vpn on`) и обновлении:**
   - Подписка обновляется **до** старта `mihomo` (до поднятия TUN) с коротким таймаутом (`VPN_UPDATE_TIMEOUT=5` / `-TimeoutSec 5`).
   - При недоступности сервера подписки и наличии существующего `config.yaml` запуск VPN **не должен блокироваться** — выводится предупреждение и стартует текущий конфиг.
   - При перезапуске трея во время `vpn upgrade` **нельзя удалять автозапуск трея** (`~/Library/LaunchAgents/com.mihomo-lite.tray.plist` на macOS и ключ реестра `HKCU:\Software\Microsoft\Windows\CurrentVersion\Run\mihomo-lite-tray` на Windows).

5. **Версионирование (`VERSION`):**
   - Трей на macOS и Windows раз в 12 часов проверяет `https://raw.githubusercontent.com/fluffystuks/mihomo-lite/main/VERSION` и один раз уведомляет о новой версии.
   - Не поднимайте `VERSION` на обычные коммиты без запроса пользователя — только при выпуске релиза.

6. **Работа с ветками Git:**
   - Все изменения сначала коммитьте и пушьте в ветку `develop` (если её ещё нет — создайте от `main`).
   - Мерджить `develop` в `main` можно **только по явной просьбе пользователя**.

## Проверка перед коммитом

После изменений обязательно запускайте проверки:

```bash
# Синтаксис zsh и bash
zsh -n vpn.zsh lib/*.zsh
bash -n vpn.zsh lib/*.zsh install.sh

# Сборка macOS tray (если менялся macos/tray.swift)
swiftc -O -framework Cocoa macos/tray.swift -o /tmp/mihomo-tray-test && rm -f /tmp/mihomo-tray-test
```

> В изолированной песочнице для `swiftc` может потребоваться `-module-cache-path /tmp/swift-module-cache`.

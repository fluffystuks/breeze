# AGENTS.md — mihomo-lite

Краткий ориентир по репозиторию для AI-агентов.

## Проверка двух ядер

- Приоритет пользователя — сохранить маршрутизацию. Эталон поведения — текущий mihomo с тем же пресетом, списками, правилами и выбором групп. Сравнивайте сработавшее правило, группу, фактический выход и DNS. Успешный разбор YAML сам по себе ничего не говорит о выборе маршрута.
- Используйте отдельный временный `MIHOMO_DIR`. Передавайте каждому ядру собственный каталог и путь к тестовому конфигу явно. Не читайте рабочую подписку и секреты для тестов. Не запускайте второй TUN на рабочей машине.
- До подтверждения совместимости оставляйте mihomo ядром по умолчанию. Не удаляйте неподдерживаемые правила ради успешной проверки. Если профиль несовместим, объясните причину и сохраните действующее ядро и конфигурацию.
- Разделяйте результаты по ОС, версии ядра и пресету. При изменении адаптера повторно проверьте оба пути генерации конфига и сценарий возврата на mihomo.

## Архитектура проекта

`mihomo-lite` — лёгкий кроссплатформенный VPN-клиент (режим `TUN`) на базе ядра `mihomo`, реализованный в виде единого нативного бинарника на **Rust** (`vpn` / `vpn.exe`) со встроенным системным треем.

| Назначение | Файл |
| --- | --- |
| Точка входа CLI и маршрутизация команд | `src/main.rs` |
| Определение путей (`cfg_dir`, `mihomo`) | `src/paths.rs` |
| API ядра (`127.0.0.1:9090`), пинг, смена нод, trace | `src/api.rs` |
| Обновление и сохранение конфигурации | `src/config.rs` |
| Загрузка подписки и сборка профиля | `src/config/subscription.rs`, `src/config/profile.rs` |
| Пресеты маршрутизации (`smart-ru`, `smart-ru-lite`, `custom`, `provider`) | `src/presets.rs` |
| Пользовательские правила (`custom-rules.txt`) и IDN | `src/rules.rs` |
| Справка, запуск и остановка ядра, автозапуск и удаление | `src/system.rs` |
| Статус, диагностика и потребление памяти | `src/system/diagnostics.rs` |
| Переключение ядер и откат | `src/system/core_switch.rs` |
| Проверка и обновление профиля MeowZ | `src/system/core_switch/validation.rs`, `src/system/core_switch/reload.rs` |
| `autoupdate` — расписание обновления подписки | `src/system/autoupdate.rs` |
| `update-check` — проверка версии клиента, состояние и подсказка в статусе | `src/system/update_check.rs` |
| `upgrade` — загрузка, проверка и замена клиента или ядра | `src/system/upgrade.rs` |
| `tray` — управление процессом и автозапуском трея | `src/system/tray_process.rs` |
| Состояние трея и обработчики действий | `src/tray.rs` |
| Меню и значок трея | `src/tray/native/menu.rs`, `src/tray/native/icon.rs` |
| Автодополнение (`zsh`, `bash`, `powershell`) | `src/completions.rs` |
| Windows-лаунчер, его сборка и установка | `windows/launcher.rs`, `build.rs`, `src/windows.rs` |
| Установщики | `install.sh`, `windows/install.ps1` |
| Сборка и проверка клиентов, публикация релизов | `.github/workflows/build-client.yml`, `.github/workflows/release.yml` |
| Версия клиента (semver) | `Cargo.toml`, `Cargo.lock`, `VERSION` |

### Как проследить вызов

- Начните с ветки команды в `src/main.rs`. Обработчики из `src/system/` доступны через `pub use` в `src/system.rs`. Для поиска реализации используйте, например, `rg 'fn cmd_autoupdate' src`.
- Для изменений подписки проверьте оба пути в `src/config.rs`. Команда `vpn update` вызывает `update_and_reload`, а `cmd_on` при запуске с обновлением вызывает `update_cfg` напрямую.
- Для действий из меню проверьте `src/tray.rs`. Например, трей вызывает `upgrade_client` напрямую, минуя разбор аргументов CLI.

## Обязательные правила

1. **Кроссплатформенный паритет:**
   - При изменении CLI-команд, пресетов или флагов обновляйте `src/main.rs`, `src/completions.rs`, `show_help()` в `src/system.rs` и `README.md`.
   - Сохраняйте совместимость кода со всеми целевыми платформами (`macos`, `linux`, `windows`) и проверяйте `#[cfg(target_os = ...)]` импорты/переменные.

2. **Хранение данных пользователя:**
   - `Paths::detect()` в `src/paths.rs` учитывает `MIHOMO_DIR`. Для тестов с записью конфигурации используйте отдельный временный каталог.
   - Все конфиги и runtime-файлы лежат в `cfg_dir` (`/opt/homebrew/etc/mihomo`, `/usr/local/etc/mihomo`, `/etc/mihomo` или `%LOCALAPPDATA%\mihomo`), а не в корне репозитория:
     `subscription.url`, `config.yaml`, `sub.txt`, `api.secret`, `preset.txt`, `mode.txt`, `custom-rules.txt`, `autostart.off`, `autoupdate.log`, `autoupdate.hours`, `client-update.state`, `update-check.off`.

3. **Кодировка Windows-установщика:**
   - `windows/install.ps1` храните в **UTF-8 с BOM** (для корректной работы кириллицы в Windows PowerShell 5.1).

4. **Поведение при запуске VPN (`vpn on`) и обновлении:**
   - Подписка обновляется **до** старта `mihomo` (до поднятия TUN) с коротким таймаутом (`timeout_override = Some(5)`).
   - При недоступности сервера подписки и наличии существующего `config.yaml` запуск VPN не блокируется — выводится предупреждение и стартует текущий конфиг.
   - При обновлении клиента (`vpn upgrade client`) автозапуск трея сохраняется.

5. **Версионирование (`VERSION` и `Cargo.toml`):**
   - Перед каждым пушем в `main` и перед публикацией релизного тега `v*` поднимайте версию клиента. Используйте следующий patch-номер, если релизу не требуется повышение minor или major.
   - Обновляйте `VERSION`, `version` в `Cargo.toml` и запись пакета `mihomo-lite` в `Cargo.lock` в одном коммите. `vpn upgrade client` обнаруживает новую сборку по номеру версии.

6. **Работа с ветками Git:**
   - Перед каждым пушем в `develop` выполните `git fetch origin` и `git merge-base --is-ancestor origin/main HEAD`. Ветка `develop` должна содержать все коммиты актуальной `main`.
   - Если `develop` отстаёт, влейте `origin/main` в `develop`, разрешите конфликты с сохранением изменений обеих веток и повторите тесты и проверку истории перед пушем.
   - Мерджить в `main` можно **только по явной просьбе пользователя**.

## Проверка перед коммитом

```bash
cargo test --offline
cargo build --release --offline
bash -n install.sh
```

Модульные тесты находятся рядом с реализацией. Для быстрой проверки запуска без сети и ошибок системных служб на Unix выполните `cargo test --offline --test lifecycle` (см. `tests/lifecycle.rs`).

`tests/release_smoke.py` устанавливает сборку на одноразовой машине GitHub Actions. `tests/network.sh` меняет маршруты и запускается только в отдельном сетевом пространстве имён через `unshare -n` на одноразовой Linux-машине CI. Порядок запуска см. в `.github/workflows/build-client.yml`.

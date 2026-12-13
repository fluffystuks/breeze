# AGENTS.md — mihomo-lite

Краткий ориентир по репозиторию для AI-агентов.

## Архитектура проекта

`mihomo-lite` — лёгкий кроссплатформенный VPN-клиент (режим `TUN`) на базе ядра `mihomo`, реализованный в виде единого нативного бинарника на **Rust** (`vpn` / `vpn.exe`) со встроенным системным треем.

| Назначение | Файл |
| --- | --- |
| Точка входа CLI и маршрутизация команд | `src/main.rs` |
| Определение путей (`cfg_dir`, `mihomo`) | `src/paths.rs` |
| API ядра (`127.0.0.1:9090`), пинг, смена нод, trace | `src/api.rs` |
| Выборочная загрузка серверов, переключение через CLI и трей, восстановление полного каталога | `src/nodes.rs` |
| Загрузка подписки и генерация `config.yaml` | `src/config.rs` |
| Пресеты маршрутизации (`smart-ru`, `smart-ru-lite`, `custom`, `provider`) | `src/presets.rs` |
| Пользовательские правила (`custom-rules.txt`) и IDN | `src/rules.rs` |
| Справка, запуск и остановка ядра, статус, диагностика, автозапуск ядра и удаление | `src/system.rs` |
| `autoupdate` — расписание обновления подписки | `src/system/autoupdate.rs` |
| `update-check` — проверка версии клиента, состояние и подсказка в статусе | `src/system/update_check.rs` |
| `upgrade` — загрузка, проверка и замена клиента или ядра | `src/system/upgrade.rs` |
| `tray` — управление процессом и автозапуском трея | `src/system/tray_process.rs` |
| Меню трея, индикатор и обработчики действий (macOS, Windows) | `src/tray.rs` |
| Автодополнение (`zsh`, `bash`, `powershell`) | `src/completions.rs` |
| Windows-лаунчер, его сборка и установка | `windows/launcher.rs`, `build.rs`, `src/windows.rs` |
| Установщики | `install.sh`, `windows/install.ps1` |
| Сборка релизов (CI/CD) | `.github/workflows/release.yml` |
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
     `subscription.url`, `config.yaml`, `nodes.full.yaml`, `sub.txt`, `api.secret`, `preset.txt`, `mode.txt`, `custom-rules.txt`, `autostart.off`, `autoupdate.log`, `autoupdate.hours`, `client-update.state`, `update-check.off`.

   - В режиме `nodes lazy` первая строка `config.yaml` содержит индекс. Полный каталог `nodes.full.yaml` обновляется вместе с активным конфигом под `update.lock`. Не выводите содержимое этих файлов в логи.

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
   - Мерджить в `main` можно **только по явной просьбе пользователя**.

## Проверка перед коммитом

```bash
cargo test --offline
cargo build --release --offline
bash -n install.sh
```

Модульные тесты находятся рядом с реализацией. Для быстрой проверки запуска без сети и ошибок системных служб на Unix выполните `cargo test --offline --test lifecycle` (см. `tests/lifecycle.rs`).

`tests/release_smoke.py` устанавливает сборку на одноразовой машине GitHub Actions. `tests/network.sh` меняет маршруты и запускается только в отдельном сетевом пространстве имён через `unshare -n` на одноразовой Linux-машине CI. Порядок запуска см. в `.github/workflows/release.yml`.

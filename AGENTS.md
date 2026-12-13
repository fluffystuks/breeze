# AGENTS.md — mihomo-lite

Краткий ориентир по репозиторию для AI-агентов.

## Архитектура проекта

`mihomo-lite` — лёгкий кроссплатформенный VPN-клиент (режим `TUN`) на базе ядра `mihomo`, реализованный в виде единого нативного бинарника на **Rust** (`vpn` / `vpn.exe`) со встроенным системным треем.

| Назначение | Файл |
| --- | --- |
| Точка входа CLI и маршрутизация команд | `src/main.rs` |
| Определение путей (`cfg_dir`, `mihomo`) | `src/paths.rs` |
| API ядра (`127.0.0.1:9090`), пинг, смена нод, trace | `src/api.rs` |
| Загрузка подписки и генерация `config.yaml` | `src/config.rs` |
| Пресеты маршрутизации (`smart-ru`, `smart-ru-lite`, `custom`, `provider`) | `src/presets.rs` |
| Пользовательские правила (`custom-rules.txt`) и IDN | `src/rules.rs` |
| Жизненный цикл (`on/off/status/doctor/autostart/autoupdate/upgrade`) | `src/system.rs` |
| Системный трей / Menu Bar (macOS, Windows) | `src/tray.rs` |
| Автодополнение (`zsh`, `bash`, `powershell`) | `src/completions.rs` |
| Установщики | `install.sh`, `windows/install.ps1` |
| Сборка релизов (CI/CD) | `.github/workflows/release.yml` |
| Версия клиента (semver) | `Cargo.toml`, `VERSION` |

## Обязательные правила

1. **Кроссплатформенный паритет:**
   - При изменении CLI-команд, пресетов или флагов обновляйте `src/main.rs`, `src/completions.rs`, `show_help()` в `src/system.rs` и `README.md`.
   - Сохраняйте совместимость кода со всеми целевыми платформами (`macos`, `linux`, `windows`) и проверяйте `#[cfg(target_os = ...)]` импорты/переменные.

2. **Хранение данных пользователя:**
   - Все конфиги и runtime-файлы лежат в `cfg_dir` (`/opt/homebrew/etc/mihomo`, `/usr/local/etc/mihomo`, `/etc/mihomo` или `%LOCALAPPDATA%\mihomo`), а не в корне репозитория:
     `subscription.url`, `config.yaml`, `sub.txt`, `api.secret`, `preset.txt`, `mode.txt`, `custom-rules.txt`, `autostart.off`, `autoupdate.log`, `autoupdate.hours`, `client-update.state`.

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

# Групповой пинг MeowZ 1.4.1

На macOS и Windows патч увеличивает число одновременных проверок группы с 16 до 512 и общий лимит проверок с 32 до 544. При общем таймауте в три секунды медленные узлы в начале списка могли оставить остальные без замера. Изменение увеличивает пиковое число открытых соединений. Лимит диагностики цепочек остаётся равным 16.

Для сборки на macOS выполните из корня mihomo-lite в окружении с зависимостями сборки MeowZ:

```bash
patch_file="$PWD/patches/meowz-1.4.1-group-delay.patch"
work=$(mktemp -d)
git clone --branch v1.4.1 --depth 1 https://github.com/BryanHeBY/MeowZ.git "$work/MeowZ" &&
cd "$work/MeowZ" &&
git apply "$patch_file" &&
cargo test -p meowz-api --test api_test group_delay &&
cargo build --release -p meowz
```

После успешной сборки остановите активный MeowZ командой `vpn off`. Из каталога сборки установите локальное ядро:

```bash
binary="$PWD/target/release/meowz"
vpn upgrade meowz "$binary" "$(shasum -a 256 "$binary" | awk '{print $1}')"
```

Для запуска выполните `vpn core meowz`, затем `vpn on --no-update`. Проверьте группу через `vpn ping`. Команда `vpn upgrade meowz` без пути и хеша устанавливает официальную сборку без патча.

#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
[[ $(uname -s) == Darwin && $(uname -m) == arm64 && $EUID -ne 0 ]] || {
    echo 'Запустите от обычного пользователя macOS arm64.' >&2
    exit 2
}

label=io.mihomo-lite.meowz-maintenance-test
helper="/Library/PrivilegedHelperTools/$label"
plist="/Library/LaunchDaemons/$label.plist"
job="system/$label"
bundle="$PWD/MeowZ-Mac/VPN/meowz"
expected=be9324ea079742cab85e63d561b60100065630639ac73c07c66d9e996f1b82cd
umask 077

boot_id() {
    /usr/sbin/sysctl -n kern.bootsessionuuid
}

digest() {
    /usr/bin/shasum -a 256 "$1" | /usr/bin/cut -d ' ' -f1
}

check_bundle() {
    [[ -x $bundle && $(digest "$bundle") == "$expected" ]] || {
        echo 'Не найдена проверенная сборка MeowZ.' >&2
        return 1
    }
}

write_fixture() {
    local output=$1
    cat >"$output/config.yaml" <<'YAML'
mode: rule
log-level: info
allow-lan: false
tun: {enable: false}
dns: {enable: false}
rules: ['MATCH,REJECT']
YAML
    cat >"$output/service.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>$label</string>
<key>ProgramArguments</key><array>
<string>$helper/meowz-test</string><string>-d</string><string>$helper</string>
<string>-f</string><string>$helper/config.yaml</string>
</array>
<key>RunAtLoad</key><true/>
</dict></plist>
EOF
    /usr/bin/plutil -lint "$output/service.plist"
}

check_fixture() {
    check_bundle
    write_fixture "$work"
    MIHOMO_DIR="$work" "$bundle" -t -d "$work" -f "$work/config.yaml"
}

stop_fixture() {
    if sudo /bin/launchctl print "$job" >/dev/null 2>&1; then
        sudo /bin/launchctl bootout "$job"
    fi
    if sudo /bin/launchctl print "$job" >/dev/null 2>&1; then
        echo 'Тестовая служба ещё зарегистрирована. Операция прервана.' >&2
        return 1
    fi
}

remove_fixture() {
    [[ -f $helper/boot-id && ! -L $helper && ! -L $plist ]] || {
        echo 'Не найдена установка этого теста.' >&2
        return 1
    }
    stop_fixture
    sudo /bin/rm -f "$plist" "$helper/meowz-test" "$helper/config.yaml" "$helper/boot-id" "$helper/meowz-next"
    # The core may create cache files in its private directory.
    sudo /bin/rm -rf "$helper"
    [[ ! -e $helper && ! -e $plist ]]
}

case "${1:-}" in
  --check)
    work=$(mktemp -d /private/tmp/meowz-maintenance-check.XXXXXXXX)
    trap '/bin/rm -rf "$work"' EXIT
    check_fixture
    MIHOMO_DIR="$work" "$bundle" -d "$work" -f "$work/config.yaml" >"$work/launch.log" 2>&1 &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; /bin/rm -rf "$work"' EXIT
    sleep 1
    if ! kill -0 "$pid" 2>/dev/null; then
        /bin/cat "$work/launch.log" >&2
        exit 1
    fi
    echo 'Запуск тестового профиля без TUN: PASS'
    ;;
  prepare)
    if [[ -e $helper || -L $helper || -e $plist || -L $plist ]] ||
        /bin/launchctl print "$job" >/dev/null 2>&1; then
        echo 'Тест уже подготовлен. Используйте finish после перезагрузки или cleanup для отмены.' >&2
        exit 1
    fi
    work=$(mktemp -d /private/tmp/meowz-maintenance-prepare.XXXXXXXX)
    trap '/bin/rm -rf "$work"' EXIT
    check_fixture
    boot_id >"$work/boot-id"
    sudo /usr/bin/install -d -o root -g wheel -m 755 "$helper"
    sudo /usr/bin/install -o root -g wheel -m 644 "$work/boot-id" "$helper/boot-id"
    sudo /usr/bin/install -o root -g wheel -m 755 "$bundle" "$helper/meowz-test"
    [[ $(digest "$helper/meowz-test") == "$expected" ]]
    sudo /usr/bin/install -o root -g wheel -m 644 "$work/config.yaml" "$helper/config.yaml"
    sudo /usr/bin/install -o root -g wheel -m 644 "$work/service.plist" "$plist"
    echo 'Тестовая служба подготовлена к следующей загрузке. Перезагрузите Mac и выполните команду с finish.'
    ;;
  finish)
    if [[ ! -r $helper/boot-id || ! -f $plist ]]; then
        echo 'Сначала выполните prepare.' >&2
        exit 1
    fi
    if [[ $(boot_id) == "$(/bin/cat "$helper/boot-id")" ]]; then
        echo 'Сессия загрузки пока прежняя. Перезагрузите Mac перед finish.' >&2
        exit 1
    fi
    check_bundle
    work=$(mktemp -d /private/tmp/meowz-maintenance-report.XXXXXXXX)
    report="$work/report.txt"
    echo "Отчёт: $report"
    (
        /usr/bin/sw_vers
        if sudo /bin/launchctl print "$job" | /usr/bin/awk '
            $1 == "state" && $2 == "=" && $3 == "running" { running=1 }
            $1 == "pid" && $2 == "=" && $3 ~ /^[1-9][0-9]*$/ { pid=1 }
            END { exit !(running && pid) }'; then
            echo 'Автозапуск после перезагрузки: PASS'
            result=0
        else
            echo 'Автозапуск после перезагрузки: FAIL'
            sudo /bin/launchctl print "$job" || true
            result=1
        fi
        stop_fixture
        before=$(/usr/bin/stat -f %i "$helper/meowz-test")
        sudo /usr/bin/install -o root -g wheel -m 755 "$bundle" "$helper/meowz-next"
        [[ $(digest "$helper/meowz-next") == "$expected" ]]
        sudo /bin/mv -f "$helper/meowz-next" "$helper/meowz-test"
        [[ $(digest "$helper/meowz-test") == "$expected" ]]
        [[ $(/usr/bin/stat -f %i "$helper/meowz-test") != "$before" ]]
        echo 'Замена тестового helper: PASS'
        remove_fixture
        echo 'Удаление тестового helper и plist: PASS'
        exit "$result"
    ) 2>&1 | tee "$report"
    ;;
  tray)
    work=$(mktemp -d /private/tmp/meowz-tray-report.XXXXXXXX)
    report="$work/report.txt"
    profile="$work/profile"
    /bin/mkdir "$profile"
    : >"$profile/update-check.off"
    echo "Отчёт: $report"
    MIHOMO_DIR="$profile" cargo build --release --offline
    vpn_bin="$(pwd -P)/target/release/vpn"
    MIHOMO_DIR="$profile" "$vpn_bin" tray run >"$work/tray.log" 2>&1 &
    tray_pid=$!
    trap 'kill "$tray_pid" 2>/dev/null || true; wait "$tray_pid" 2>/dev/null || true' EXIT
    (
        sleep 1
        kill -0 "$tray_pid" 2>/dev/null
        echo 'В новой иконке откройте «Ядро клиента», выберите «MeowZ (экспериментально)» и нажмите Enter здесь.'
        read -r
        [[ $(/bin/cat "$profile/core.txt") == meowz && ! -e $profile/managed-core.txt ]]
        MIHOMO_DIR="$profile" "$vpn_bin" core
        echo 'Выбор MeowZ через меню → CLI: PASS'
        MIHOMO_DIR="$profile" "$vpn_bin" core mihomo
        echo 'Подождите до 12 секунд и снова откройте меню. Если галочка у mihomo, введите yes.'
        read -r answer
        [[ $answer == yes ]]
        [[ $(/bin/cat "$profile/core.txt") == mihomo && ! -e $profile/managed-core.txt ]]
        echo 'Выбор mihomo через CLI → меню: PASS (подтверждено пользователем)'
    ) 2>&1 | tee "$report"
    ;;
  cleanup)
    remove_fixture
    echo 'Тестовый helper и plist удалены.'
    ;;
  *)
    echo "Использование: bash $0 {--check|prepare|finish|tray|cleanup}" >&2
    exit 2
    ;;
esac

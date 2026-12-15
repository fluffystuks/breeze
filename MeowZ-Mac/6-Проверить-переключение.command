#!/bin/bash
set -euo pipefail

if [[ ${1:-} == --help ]]; then
    echo 'Использование: 6-Проверить-переключение.command [launchd|homebrew]'
    exit 0
fi
model=$(/usr/sbin/sysctl -n hw.model 2>/dev/null || true)
[[ $model == VirtualMac* && $EUID -ne 0 ]] || {
    echo 'Запустите от обычного пользователя внутри одноразовой macOS VM (VirtualMac).' >&2
    exit 1
}
cd "$(dirname "$0")/.."
prefix=/usr/local
[[ ! -d /opt/homebrew ]] || prefix=/opt/homebrew
export PATH="$prefix/bin:$PATH"
export MIHOMO_DIR="$prefix/etc/mihomo"
export MIHOMO_VM_HANDOVER=disposable
unset MIHOMO_VM_FAIL_READY
helper=/Library/PrivilegedHelperTools/mihomo-lite
backend=homebrew
job=homebrew.mxcl.mihomo
if [[ -f $helper/mihomo ]]; then
    backend=launchd
    job=io.mihomo-lite.core
else
    command -v brew >/dev/null
    [[ -x $prefix/bin/mihomo ]]
    for plist in "$prefix/opt/mihomo/"*.plist; do
        [[ -f $plist ]] || continue
        job=$(/usr/bin/plutil -extract Label raw -o - "$plist")
        break
    done
fi
[[ $# -le 1 && ${1:-$backend} == "$backend" ]] || {
    echo "На этой VM обнаружен backend $backend." >&2
    exit 2
}
for file in "$MIHOMO_DIR/config.yaml" "$helper/meowz" "$helper/meowz.plist"; do
    [[ -f $file ]] || { echo "Не найден $file" >&2; exit 1; }
done
/usr/bin/plutil -lint "$helper/meowz.plist"
for name in mihomo meowz; do
    if /usr/bin/pgrep -x "$name" >/dev/null; then
        echo "Сначала остановите $name в госте." >&2
        exit 1
    fi
done
if [[ -f $MIHOMO_DIR/managed-core.txt && $(cat "$MIHOMO_DIR/managed-core.txt") != mihomo ]]; then
    echo 'Исходным ядром должен быть mihomo.' >&2
    exit 1
fi
echo "Backend $backend. Нужен снимок VM и отдельный тестовый профиль с включённым TUN."
read -r -p 'Введите VM для запуска проверки: ' confirm
[[ $confirm == VM ]]

umask 077
report=$(mktemp -d /private/tmp/mihomo-handover.XXXXXXXX)
echo "Отчёт: $report"
export CARGO_TARGET_DIR="$report/target"
cargo build --locked --release --features macos-vm-handover
vpn="$CARGO_TARGET_DIR/release/vpn"
sudo -v

snapshot() {
    local phase=$1 file
    mkdir "$report/$phase"
    /usr/sbin/scutil --dns >"$report/$phase/dns"
    /usr/sbin/netstat -rn >"$report/$phase/routes"
    /sbin/ifconfig -l | tr ' ' '\n' | sort >"$report/$phase/interfaces"
    for family in inet inet6; do
        /sbin/route -n get "-$family" default 2>/dev/null |
            awk '/gateway:|interface:/' >"$report/$phase/default-$family" || true
    done
    "$vpn" core >"$report/$phase/core"
    /bin/launchctl print-disabled system | awk -v job="$job"         'index($0, "\"" job "\"") || /"io.mihomo-lite.meowz"/'         >"$report/$phase/launchd-disabled"
    for service in "$job" io.mihomo-lite.meowz; do
        /bin/launchctl print "system/$service" >"$report/$phase/$service" 2>&1 || true
    done
    for file in "$MIHOMO_DIR/autostart.off" /Library/LaunchDaemons/io.mihomo-lite.core.plist         /Library/LaunchDaemons/io.mihomo-lite.meowz.plist; do
        if [[ -f $file ]]; then /usr/bin/shasum -a 256 "$file"; else echo "absent $file"; fi
    done >"$report/$phase/autostart"
    if [[ $backend == homebrew ]]; then
        find /Library/LaunchDaemons -maxdepth 1 -name '*mihomo*.plist' -exec /usr/bin/shasum -a 256 {} \; |
            sort >>"$report/$phase/autostart"
    fi
}
require_running() {
    local name=$1 service=$2 other=mihomo
    [[ $name != mihomo ]] || other=meowz
    for ((attempt=0; attempt<30; attempt++)); do
        if /usr/bin/pgrep -x "$name" >/dev/null &&
            /bin/launchctl print "system/$service" >/dev/null 2>&1; then
            if /usr/bin/pgrep -x "$other" >/dev/null; then return 1; fi
            /sbin/ifconfig -l | tr ' ' '\n' | sort >"$report/current-interfaces"
            if comm -13 "$report/before/interfaces" "$report/current-interfaces" | grep '^utun' >/dev/null; then
                return 0
            fi
        fi
        sleep 1
    done
    echo "Не подтверждены служба и новый utun для $name." >&2
    return 1
}
require_stopped() {
    local service=$1
    for ((attempt=0; attempt<30; attempt++)); do
        if ! /usr/bin/pgrep -x meowz >/dev/null &&
            ! /bin/launchctl print "system/$service" >/dev/null 2>&1; then
            return 0
        fi
        sleep 1
    done
    echo "MeowZ или его служба остались после vpn off." >&2
    return 1
}
check_meowz_client() {
    local service=io.mihomo-lite.meowz
    "$vpn" core >"$report/meowz-client-core"
    grep -Fx 'Ядро клиента: meowz' "$report/meowz-client-core"
    "$vpn" status >"$report/meowz-client-status"
    grep -F 'Статус: ВКЛЮЧЁН (meowz)' "$report/meowz-client-status"
    if grep -Fq 'API недоступен' "$report/meowz-client-status"; then
        echo 'API MeowZ недоступен после переключения.' >&2
        return 1
    fi
    "$vpn" doctor >"$report/meowz-client-doctor"
    grep -F '[OK] API ' "$report/meowz-client-doctor"
    grep -F '[OK] TUN: включён' "$report/meowz-client-doctor"
    "$vpn" mode rule >"$report/meowz-client-mode"
    grep -Fx 'Режим переключён на: rule' "$report/meowz-client-mode"
    "$vpn" mode >>"$report/meowz-client-mode"
    grep -F 'Текущий режим: rule' "$report/meowz-client-mode"
    "$vpn" trace 1 >"$report/meowz-client-trace"
    "$vpn" autostart status >"$report/meowz-client-autostart"
    grep -F 'Автозапуск MeowZ:' "$report/meowz-client-autostart"

    local pid_before pid_after
    pid_before=$(/usr/bin/pgrep -x meowz)
    "$vpn" restart >"$report/meowz-client-restart"
    require_running meowz "$service"
    pid_after=$(/usr/bin/pgrep -x meowz)
    [[ $pid_before != "$pid_after" ]]
    "$vpn" off >"$report/meowz-client-off"
    require_stopped "$service"
    "$vpn" status >>"$report/meowz-client-off"
    grep -Fx 'Статус: ВЫКЛЮЧЕН' "$report/meowz-client-off"
    "$vpn" on --no-update >"$report/meowz-client-on"
    require_running meowz "$service"
    "$vpn" status >>"$report/meowz-client-on"
    grep -F 'Статус: ВКЛЮЧЁН (meowz)' "$report/meowz-client-on"
    echo 'Команды клиента на службе MeowZ: PASS' | tee "$report/meowz-client-summary"
}
cleanup() {
    local result=$?
    trap - EXIT INT TERM
    if ! "$vpn" core mihomo || ! "$vpn" off; then
        echo 'Автоматическое завершение не удалось. Восстановите снимок VM.' >&2
        result=1
    fi
    snapshot after || result=1
    for file in dns default-inet default-inet6 autostart launchd-disabled; do
        diff -u "$report/before/$file" "$report/after/$file" || result=1
    done
    for name in mihomo meowz; do
        if /usr/bin/pgrep -x "$name" >/dev/null; then result=1; fi
    done
    if (( result == 0 )); then echo 'Переключение и восстановление прошли.'; fi
    echo "Полные снимки маршрутов и служб: $report"
    exit "$result"
}
snapshot before
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
"$vpn" on --no-update
require_running mihomo "$job"
snapshot mihomo
"$vpn" core meowz
require_running meowz io.mihomo-lite.meowz
snapshot meowz
check_meowz_client
"$vpn" core mihomo
require_running mihomo "$job"
snapshot rollback
if MIHOMO_VM_FAIL_READY=1 "$vpn" core meowz >"$report/injected-failure" 2>&1; then
    echo 'При внедрённом отказе команда неожиданно завершилась успешно.' >&2
    exit 1
fi
grep -F 'VM trial: injected MeowZ readiness failure' "$report/injected-failure"
require_running mihomo "$job"
snapshot failure-rollback
echo 'Сравнение маршрутов и DNS при работающем mihomo после возврата'
for file in dns default-inet default-inet6; do
    diff -u <(sed -E 's/utun[0-9]+/utun/g' "$report/mihomo/$file") \
        <(sed -E 's/utun[0-9]+/utun/g' "$report/rollback/$file")
    diff -u <(sed -E 's/utun[0-9]+/utun/g' "$report/mihomo/$file") \
        <(sed -E 's/utun[0-9]+/utun/g' "$report/failure-rollback/$file")
done
for phase in rollback failure-rollback; do
    diff -u "$report/mihomo/autostart" "$report/$phase/autostart"
    diff -u "$report/mihomo/launchd-disabled" "$report/$phase/launchd-disabled"
done

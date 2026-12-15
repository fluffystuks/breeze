#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
[[ $(uname -s) == Darwin && $(uname -m) == arm64 && $EUID -ne 0 ]] || {
    echo 'Запустите от обычного пользователя macOS arm64.' >&2
    exit 2
}
scenario=${1:-lifecycle}
case "$scenario" in
    lifecycle|provider|tray|network|final|p0|ipv4) ;;
    *) echo "Использование: bash $0 [provider|tray|network|final|p0|ipv4]" >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || exit 2
root="$PWD"
helper=/Library/PrivilegedHelperTools/io.mihomo-lite.meowz-client-test
job=system/io.mihomo-lite.meowz-client-test
mihomo_job="$job.mihomo"
bundle="$root/MeowZ-Mac/VPN/meowz"
expected=be9324ea079742cab85e63d561b60100065630639ac73c07c66d9e996f1b82cd
python=/Library/Frameworks/Python.framework/Versions/3.13/bin/python3
vpn=$(command -v vpn)
mihomo=/Library/PrivilegedHelperTools/mihomo-lite/mihomo
if [[ ! -x $mihomo ]]; then
    mihomo=$(command -v mihomo)
fi
[[ -z ${MIHOMO_DIR:-} && -x $python && -x $bundle ]] || {
    echo 'Нужны стандартный каталог рабочего VPN, Python 3.13 и локальная сборка MeowZ.' >&2
    exit 1
}
[[ $(/usr/bin/shasum -a 256 "$bundle" | /usr/bin/cut -d ' ' -f1) == "$expected" ]]
if [[ -e $helper || -L $helper ]] || /bin/launchctl print "$job" >/dev/null 2>&1 \
    || /bin/launchctl print "$mihomo_job" >/dev/null 2>&1; then
    echo "Осталась предыдущая тестовая установка: $helper" >&2
    exit 1
fi
if ! /usr/bin/pgrep -x mihomo >/dev/null || /usr/bin/pgrep -x meowz >/dev/null; then
    echo 'Сначала включите рабочий VPN на mihomo и остановите остальные VPN.' >&2
    exit 1
fi
umask 077
trial=$(mktemp -d /private/tmp/meowz-client-tun.XXXXXXXX)
report="$trial/report.txt"
echo "Отчёт: $report"
exec > >(tee -a "$report") 2>&1

echo "Сценарий: $scenario"
if [[ $scenario != p0 && $scenario != ipv4 ]]; then
    export CARGO_TARGET_DIR="$trial/target"
    MIHOMO_DIR="$trial" cargo build --locked --offline --release --features macos-host-smoke
    test_vpn="$CARGO_TARGET_DIR/release/vpn"
    profile="$helper/profile"
    write_plist() {
        local file=$1 label=$2 binary=$3 home=$4
        cat >"$file" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>$label</string>
<key>RunAtLoad</key><true/>
<key>ProgramArguments</key><array>
<string>$binary</string><string>-d</string><string>$home</string>
<string>-f</string><string>$home/config.yaml</string>
</array></dict></plist>
EOF
        /usr/bin/plutil -lint "$file"
    }
    write_plist "$trial/service.plist" "${job#system/}" "$helper/meowz" "$profile/meowz"
    write_plist "$trial/failure.plist" "${job#system/}" /usr/bin/false "$profile/meowz"
    write_plist "$trial/mihomo.plist" "${mihomo_job#system/}" "$helper/mihomo" "$profile"
fi
sw_vers
"$mihomo" -v
"$bundle" -V
printf 'SHA-256 MeowZ: %s\n' "$expected"
if [[ $scenario == network || $scenario == final || $scenario == p0 || $scenario == ipv4 ]]; then
    if [[ $scenario == ipv4 ]]; then
        curl_bin=/usr/bin/curl
    else
        curl_bin=/opt/homebrew/opt/curl/bin/curl
        [[ -x $curl_bin ]] && "$curl_bin" -V | grep -qw HTTP3 || {
            echo 'Нужен Homebrew curl с HTTP3.'
            exit 1
        }
    fi
    profiles="$trial/profiles"
    if [[ ( $scenario == p0 || $scenario == ipv4 ) && -n ${MEOW_AB_PROFILES:-} ]]; then
        profiles=$(cd "$MEOW_AB_PROFILES" && pwd -P)
        [[ -r $profiles/lists.json && -r $profiles/mihomo/config.yaml && -r $profiles/meowz/config.yaml ]]
        echo "Подготовленные тестовые профили: $profiles"
    else
        printf '%s\n' 'DOMAIN,api.ipify.org,DIRECT' >"$trial/rules.txt"
        preset=${MEOW_AB_PRESET:-smart-ru-lite}
        case "$preset" in smart-ru|smart-ru-lite) ;; *) echo 'Выберите smart-ru или smart-ru-lite'; exit 2 ;; esac
        echo "Подготовка $preset для A/B"
        MIHOMO_DIR="$trial" MEOW_AB_PRESET="$preset" "$python" -EsB experiments/meowz/smart_ru_ab.py prepare \
            "$mihomo" "$bundle" "$trial/profiles" --rules "$trial/rules.txt"
    fi
fi
sudo -v

dns_backup() {
    sudo "$python" -EsB - "$root" "$helper/dns-state" "$1" <<'PY'
from pathlib import Path
import sys
sys.path.insert(0, str(Path(sys.argv[1]) / "MeowZ-Mac" / "VPN"))
import mac
mac.state = Path(sys.argv[2])
if sys.argv[3] == "save":
    mac.save_dns()
else:
    mac.restore()
PY
}

snapshot() {
    local phase=$1 family
    /usr/sbin/scutil --dns >"$trial/$phase-dns"
    /sbin/ifconfig -l | tr ' ' '\n' | sort >"$trial/$phase-interfaces"
    for family in inet inet6; do
        /sbin/route -n get "-$family" default 2>/dev/null |
            awk '/gateway:|interface:/' >"$trial/$phase-$family" || true
    done
}

same_network() {
    local entry
    for entry in dns interfaces inet inet6; do
        cmp -s "$trial/before-$entry" "$trial/after-$entry" || return 1
    done
}

run_client() {
    MIHOMO_DIR="$profile" "$test_vpn" "$@"
}

source experiments/meowz/client-tun-actions.sh
if [[ $scenario == tray ]]; then autostart_snapshot >"$trial/autostart-before"; fi
stopped_mihomo=0
network_saved=0
network_result=0
scenario_completed=0
fixture_pid=
tray_pid=
stop_job() {
    if /bin/launchctl print "$1" >/dev/null 2>&1; then
        sudo /bin/launchctl bootout "$1"
    fi
}

cleanup() {
    local result=$? attempt
    trap - EXIT INT TERM
    set +e
    if (( result == 0 && ! scenario_completed )); then
        echo "Сценарий $scenario прерван до завершения."
        result=1
    fi
    if [[ -n $tray_pid ]]; then
        kill "$tray_pid" 2>/dev/null
        wait "$tray_pid" 2>/dev/null
    fi
    if [[ -n $fixture_pid ]]; then
        kill "$fixture_pid"
        wait "$fixture_pid" 2>/dev/null
    fi
    stop_job "$job" || result=1
    stop_job "$mihomo_job" || result=1
    if (( stopped_mihomo )); then
        for ((attempt=0; attempt<40; attempt++)); do
            if ! /usr/bin/pgrep -x meowz >/dev/null && ! /usr/bin/pgrep -x mihomo >/dev/null; then
                break
            fi
            sleep 0.3
        done
        if /usr/bin/pgrep -x meowz >/dev/null || /usr/bin/pgrep -x mihomo >/dev/null; then
            echo "Ядро ещё работает. Отчёт: $report"
            exit 1
        fi
    fi
    if /bin/launchctl print "$job" >/dev/null 2>&1 || /bin/launchctl print "$mihomo_job" >/dev/null 2>&1; then
        echo "Тестовая служба ещё зарегистрирована. Отчёт: $report"
        exit 1
    fi
    if (( network_saved )); then
        if ! snapshot after; then
            echo "Не удалось снять состояние сети. Отчёт: $report"
            exit 1
        fi
        if ! cmp -s "$trial/before-dns" "$trial/after-dns"; then
            echo 'DNS отличается. Восстанавливаю сохранённые настройки.'
            dns_backup restore || result=1
        fi
        for ((attempt=0; attempt<10; attempt++)); do
            snapshot after
            if same_network; then break; fi
            sleep 1
        done
        if ! same_network; then
            echo "Автовосстановление сети не подтверждено. Снимки: $trial"
            exit 1
        fi
        echo 'DNS, интерфейсы и маршруты по умолчанию восстановлены.'
    fi
    sudo /bin/rm -rf "$helper" || result=1
    if (( stopped_mihomo )); then
        "$vpn" on --no-update || result=1
        "$vpn" status >"$trial/mihomo-after.txt" 2>&1
        if grep -F 'Статус: ВКЛЮЧЁН (mihomo)' "$trial/mihomo-after.txt"; then
            echo 'Рабочий mihomo запущен.'
        else
            echo 'Не удалось подтвердить возврат mihomo.'
            result=1
        fi
    fi
    if [[ $scenario == tray ]]; then
        autostart_snapshot >"$trial/autostart-after" || result=1
        if diff -u "$trial/autostart-before" "$trial/autostart-after"; then
            echo 'Снимки автозапуска совпали.'
        else
            result=1
        fi
    fi
    echo "Код сценария $scenario: $result"
    echo "Готово: $report"
    exit "$result"
}

sudo /bin/mkdir -m 755 "$helper"
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
if [[ $scenario != p0 && $scenario != ipv4 ]]; then
    sudo /usr/bin/install -d -o "$(id -u)" -g wheel -m 700 "$profile"
    sudo /usr/bin/install -o root -g wheel -m 755 "$bundle" "$helper/meowz"
    [[ $(/usr/bin/shasum -a 256 "$helper/meowz" | /usr/bin/cut -d ' ' -f1) == "$expected" ]]
    sudo /usr/bin/install -o root -g wheel -m 755 "$mihomo" "$helper/mihomo"
    sudo /usr/bin/install -o root -g wheel -m 644 "$trial/mihomo.plist" "$helper/mihomo.plist"
    sudo /usr/bin/install -o root -g wheel -m 644 "$trial/failure.plist" "$helper/service.plist"

    version=1
    if [[ $scenario == provider || $scenario == network ]]; then version=nodes-1; fi
    echo "$version" >"$trial/subscription-version"
    "$python" -EsB experiments/meowz/client-tun-fixture.py "$trial" >"$trial/fixture.log" 2>&1 &
    fixture_pid=$!
    for ((attempt=0; attempt<30; attempt++)); do
        [[ -s $trial/fixture-port ]] && break
        kill -0 "$fixture_pid"
        sleep 0.1
    done
    read -r fixture_port <"$trial/fixture-port"
    printf 'http://127.0.0.1:%s/subscription\n' "$fixture_port" >"$profile/subscription.url"
    printf 'provider\n' >"$profile/preset.txt"
fi

stopped_mihomo=1
"$vpn" off
for ((attempt=0; attempt<30; attempt++)); do
    if ! /usr/bin/pgrep -x mihomo >/dev/null; then break; fi
    sleep 0.3
done
if /usr/bin/pgrep -x mihomo >/dev/null; then
    echo 'mihomo ещё запущен. Прогон отменён.'
    exit 1
fi
for port in 7890 9090; do
    if sudo /usr/sbin/lsof -nP -iTCP:"$port" -sTCP:LISTEN; then
        echo "Порт $port занят. Прогон отменён."
        exit 1
    fi
done
snapshot before
if grep -q 'utun' "$trial/before-inet" "$trial/before-inet6"; then
    echo 'Обнаружен другой VPN. Прогон отменён.'
    exit 1
fi
dns_backup save
network_saved=1

if [[ $scenario == network ]]; then
    for test_case in ttl dns-failure; do
        options=("$mihomo" "$bundle")
        if [[ $test_case == dns-failure ]]; then options+=(--dns-failure); fi
        code=0
        MIHOMO_DIR="$trial" "$python" -EsB experiments/meow/decisions.py "${options[@]}" >"$trial/$test_case.log" 2>&1 || code=$?
        echo "DNS без TUN, $test_case: код $code, журнал $trial/$test_case.log"
        tail -6 "$trial/$test_case.log"
        if (( code != 0 )); then network_result=1; fi
    done
    sudo -v
    echo 'Введите отдельную тестовую ноду VLESS Reality с UDP.'
    sudo /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -EsB \
        experiments/meowz/smart_ru_ab.py compare "$profiles" "$mihomo" "$bundle" \
        "$trial/transport" --transports --curl "$curl_bin" || network_result=1
    if [[ -f $trial/transport/comparison.json ]]; then
        cat "$trial/transport/comparison.json"
    fi
fi
if [[ $scenario == final || $scenario == p0 ]]; then
    dns_args=()
    if [[ $scenario == p0 ]]; then
        dns_args=(--dns-zone "${MEOW_DNS_ZONE:-1-1-1-1.2606-4700-4700--1111.sslip.io}"
                  --dns-server "${MEOW_DNS_SERVER:-1.1.1.1}" --dns-capture)
    elif [[ -n ${MEOW_DNS_ZONE:-} || -n ${MEOW_DNS_SERVER:-} ]]; then
        dns_args=(--dns-zone "${MEOW_DNS_ZONE:?}" --dns-server "${MEOW_DNS_SERVER:?}" --dns-capture)
    fi
    echo 'Введите отдельную тестовую ноду VLESS Reality с UDP.'
    sudo /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -EsB \
        experiments/meowz/smart_ru_ab.py compare "$profiles" "$mihomo" "$bundle" \
        "$trial/controls" --dns-only --app-probes --closing-checks --curl "$curl_bin" ${dns_args[@]+"${dns_args[@]}"} \
        || network_result=1
fi
if [[ $scenario == network || $scenario == final ]]; then
    snapshot after
    same_network || { echo 'Сеть после A/B отличается от исходной'; exit 1; }
    if /usr/bin/pgrep -x meowz >/dev/null || /usr/bin/pgrep -x mihomo >/dev/null; then exit 1; fi
fi
if [[ $scenario == ipv4 ]]; then
    echo 'Введите отдельную тестовую ноду VLESS Reality.'
    sudo /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -EsB \
        experiments/meowz/smart_ru_ab.py compare "$profiles" "$mihomo" "$bundle" \
        "$trial/warm-ipv4" --dns-only --app-probes --warm-ipv4 --curl "$curl_bin" || network_result=1
fi
if [[ $scenario == p0 || $scenario == ipv4 ]]; then
    scenario_completed=1
    exit "$network_result"
fi

api() {
    printf 'header = "Authorization: Bearer %s"\n' "$(/bin/cat "$profile/api.secret")" |
        /usr/bin/curl --noproxy '*' -fsS --max-time 2 --config - "http://127.0.0.1:9090/$1"
}

check_selection() {
    api proxies | "$python" -EsB -c '
import json, sys
assert json.load(sys.stdin)["proxies"]["Smoke"]["now"] == "smoke-b"
'
}

run_client update
mkdir "$profile/meowz"
printf 'meowz\n' >"$profile/meowz/.managed-by-vpn"
printf 'before handover\n' >"$profile/meowz/rollback-marker"
printf 'mihomo\n' >"$profile/managed-core.txt"
printf 'mihomo\n' >"$profile/core.txt"
/bin/cp "$profile/config.yaml" "$trial/before-handover.yaml"

sudo /bin/launchctl bootstrap system "$helper/mihomo.plist"
for ((attempt=0; attempt<30; attempt++)); do
    if api version >"$trial/mihomo-version.json" 2>/dev/null; then break; fi
    sleep 0.3
done
/bin/launchctl print "$mihomo_job" >"$trial/mihomo-before-launchd.txt"
run_client status | grep -F 'Статус: ВКЛЮЧЁН (mihomo)'
run_client use smoke-b Smoke
check_selection
mihomo_pid=$(/usr/bin/pgrep -x mihomo)
snapshot source
comm -13 "$trial/before-interfaces" "$trial/source-interfaces" | grep '^utun'

if run_client core meowz >"$trial/handover-failure.txt" 2>&1; then
    echo 'При отказе тестовой службы переключение неожиданно завершилось успешно.'
    exit 1
fi
cat "$trial/handover-failure.txt"
grep -F 'meowz не подтвердил готовность API. Прежнее состояние восстановлено' "$trial/handover-failure.txt"
if /bin/launchctl print "$job" >/dev/null 2>&1 || /usr/bin/pgrep -x meowz >/dev/null; then
    echo 'Служба MeowZ осталась после отката.'
    exit 1
fi
[[ $(/usr/bin/pgrep -x mihomo) != "$mihomo_pid" ]]
/bin/launchctl print "$mihomo_job" >"$trial/mihomo-rollback-launchd.txt"
run_client status | grep -F 'Статус: ВКЛЮЧЁН (mihomo)'
check_selection
cmp "$trial/before-handover.yaml" "$profile/config.yaml"
[[ $(cat "$profile/core.txt" "$profile/managed-core.txt") == $'mihomo\nmihomo' ]]
grep -Fx 'before handover' "$profile/meowz/rollback-marker"
[[ ! -e $profile/meowz.previous ]]
snapshot rollback
for entry in dns inet inet6; do
    diff -u <(sed -E 's/utun[0-9]+/utun/g' "$trial/source-$entry") \
        <(sed -E 's/utun[0-9]+/utun/g' "$trial/rollback-$entry")
done
comm -13 "$trial/before-interfaces" "$trial/rollback-interfaces" | grep '^utun'
echo 'Автоматический откат при отказе службы launchd: PASS'

sudo /usr/bin/install -o root -g wheel -m 644 "$trial/service.plist" "$helper/service.plist"
run_client core meowz
if /bin/launchctl print "$mihomo_job" >/dev/null 2>&1 || /usr/bin/pgrep -x mihomo >/dev/null; then
    echo 'Тестовый mihomo остался после переключения.'
    exit 1
fi
run_client on --no-update
run_client status >"$trial/status.txt"
grep -F 'Статус: ВКЛЮЧЁН (meowz)' "$trial/status.txt"
if grep -Fq 'API недоступен' "$trial/status.txt"; then
    echo 'API MeowZ недоступен.'
    exit 1
fi
run_client core
run_client mode | grep -F 'Текущий режим: rule'
snapshot during
comm -13 "$trial/before-interfaces" "$trial/during-interfaces" | grep '^utun'
run_client use smoke-a Smoke
api proxies | "$python" -EsB -c '
import json, sys
assert json.load(sys.stdin)["proxies"]["Smoke"]["now"] == "smoke-a"
'
run_client use smoke-b Smoke
check_selection

case "$scenario" in
    provider)
        provider_pid=$(/usr/bin/pgrep -x meowz)
        MIHOMO_DIR="$profile" "$python" -EsB experiments/meowz/check-provider-tun.py "$test_vpn" "$profile" "$trial"
        [[ $(/usr/bin/pgrep -x meowz) == "$provider_pid" ]]
        snapshot provider
        comm -13 "$trial/before-interfaces" "$trial/provider-interfaces" | grep '^utun'
        tun_probe connected
        run_client off
        scenario_completed=1
        exit 0
        ;;
    final)
        for cycle in 1 2; do
            run_client core mihomo
            /bin/launchctl print "$mihomo_job" >/dev/null
            run_client core meowz
            tray_started
            check_selection
            [[ ! -e $profile/meowz.previous && ! -L $profile/meowz.previous ]]
            echo "Повторное переключение $cycle: PASS"
        done
        run_client off
        tray_stopped
        scenario_completed=1
        exit "$network_result"
        ;;
    tray|network)
        if [[ $scenario == tray ]]; then
            check_tray
        else
            check_network
        fi
        scenario_completed=1
        exit "$network_result"
        ;;
esac

run_client ping Smoke | tee "$trial/ping.txt"
grep -E '^\* +[0-9]+\. +[1-9][0-9]* ms +smoke-b$' "$trial/ping.txt"
grep -Fx 'probe 204' "$trial/fixture.log"

api rules >"$trial/rules-before.json"
if grep -Fq 'updated.smoke.invalid' "$trial/rules-before.json"; then
    echo 'Правило обновления уже загружено до vpn update.'
    exit 1
fi
pid_before=$(/usr/bin/pgrep -x meowz)
printf '2\n' >"$trial/subscription-version"
run_client update | tee "$trial/update.txt"
grep -Fx 'Профиль MeowZ обновлён' "$trial/update.txt"
grep -Fx 'subscription 2' "$trial/fixture.log"
api rules >"$trial/rules-after.json"
"$python" -EsB - "$trial/rules-after.json" <<'PYRULE'
import json
import sys
with open(sys.argv[1]) as rules:
    assert any(rule["payload"] == "updated.smoke.invalid" and rule["proxy"] == "REJECT"
               for rule in json.load(rules)["rules"])
PYRULE
grep -F 'updated.smoke.invalid' "$profile/config.yaml" >"$trial/subscription-applied.txt"
[[ $(/usr/bin/pgrep -x meowz) == "$pid_before" ]]
check_selection
snapshot after-update
comm -13 "$trial/before-interfaces" "$trial/after-update-interfaces" | grep '^utun'
echo 'Выбор ноды, пинг и обновление подписки с TUN: PASS'

run_client trace 1
/bin/launchctl print "$job" >"$trial/launchd.txt"
pid_before=$(/usr/bin/pgrep -x meowz)
run_client restart
pid_after=$(/usr/bin/pgrep -x meowz)
[[ $pid_before != "$pid_after" ]]
echo 'MeowZ перезапущен, PID изменился.'
check_selection
run_client off
if /usr/bin/pgrep -x meowz >/dev/null || /bin/launchctl print "$job" >/dev/null 2>&1; then
    echo 'MeowZ или его служба остались после vpn off.'
    exit 1
fi
run_client status | grep -Fx 'Статус: ВЫКЛЮЧЕН'
echo 'Изолированный прогон команд клиента с TUN: PASS'
scenario_completed=1

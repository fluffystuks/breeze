#!/usr/bin/env bash
# Run against the installed client with its current VPN session.
set -euo pipefail

usage() {
    cat <<'HELP'
Использование: bash tests/mac_vpn_check.sh [--vpn ПУТЬ] [--expect-core mihomo|meowz]
                                           [--expect-fake-ip] [--interactive]
               bash tests/mac_vpn_check.sh --loopback MIHOMO MEOWZ
  --vpn ПУТЬ       Проверяемый vpn. По умолчанию берётся из PATH.
  --expect-core    Проверить, что клиент управляет указанным запущенным ядром.
  --expect-fake-ip Требовать перехват DNS по UDP и TCP с ответом Fake-IP.
  --interactive    Добавить ручную проверку трея и фактического маршрута.
  --loopback      Прогнать проверки профилей, переключения и отката без TUN.
                  Нужны Cargo, зависимости проекта и абсолютные пути к двум ядрам.

Запускайте от обычного пользователя с уже подключённым VPN.
Скрипт проверяет текущий профиль. Для сравнения запустите отдельно с каждым ядром.
Коды выхода: 0 — выполненные проверки прошли, 1 — есть сбои, 2 — неверный запуск.
HELP
}

if [[ "${1:-}" == --loopback ]]; then
    if [[ $# -ne 3 || "$2" != /* || "$3" != /* || ! -x "$2" || ! -x "$3" ]]; then
        usage >&2
        exit 2
    fi
    repo_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
    test_dir=$(mktemp -d)
    trap 'rmdir "$test_dir" 2>/dev/null || true' EXIT
    for test in check_reality_profiles local_handover local_provider_rollback; do
        MIHOMO_DIR="$test_dir" TEST_MIHOMO="$2" TEST_MEOWZ="$3" \
            cargo test --offline --manifest-path "$repo_dir/Cargo.toml" "$test" -- --ignored
    done
    exit 0
fi

vpn_bin=vpn
expected_core=
expect_fake_ip=false
interactive=false
while [[ $# -gt 0 ]]; do
    case "$1" in
        --vpn|--expect-core)
            if [[ $# -lt 2 || -z "$2" || "$2" == --* ]]; then
                usage >&2
                exit 2
            fi
            if [[ "$1" == --vpn ]]; then vpn_bin="$2"; else expected_core="$2"; fi
            shift 2
            ;;
        --expect-fake-ip) expect_fake_ip=true; shift ;;
        --interactive) interactive=true; shift ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
case "$expected_core" in
    ''|mihomo|meowz) ;;
    *) usage >&2; exit 2 ;;
esac
if [[ "$(uname -s)" != Darwin || "$EUID" -eq 0 ]]; then
    printf 'Запустите этот скрипт на macOS от обычного пользователя.\n' >&2
    exit 2
fi
if ! command -v "$vpn_bin" >/dev/null; then
    printf 'Команда vpn не найдена. Укажите путь через --vpn.\n' >&2
    exit 2
fi
if "$interactive" && [[ ! -t 0 ]]; then
    printf 'Для --interactive нужен терминал со стандартным вводом.\n' >&2
    exit 2
fi

failures=0
fail() {
    printf '[FAIL] %s\n' "$*"
    failures=$((failures + 1))
}

printf 'macOS %s · %s\n' "$(sw_vers -productVersion)" "$(uname -m)"
if version=$("$vpn_bin" version); then
    printf 'Клиент %s\n' "$version"
else
    fail 'Не удалось получить версию клиента.'
fi
if ! core_status=$("$vpn_bin" core); then
    fail 'Не удалось определить ядро клиента.'
    exit 1
fi
printf '%s\n' "$core_status"
managed=$(awk '/^Ядро клиента: / {print $NF}' <<<"$core_status")
observed=$(awk '/^Обнаружен процесс: / {print $NF}' <<<"$core_status")
if [[ -z "$observed" || "$observed" != "$managed" ]]; then
    fail 'Запустите управляемое ядро и повторите проверку.'
    exit 1
fi
if [[ -n "$expected_core" && "$observed" != "$expected_core" ]]; then
    fail "Ожидалось ядро $expected_core, обнаружено $observed."
    exit 1
fi
"$vpn_bin" tray status || fail 'Не удалось определить состояние трея.'

route_interface() {
    local route_info
    if route_info=$(route -n get -inet "$1" 2>/dev/null); then
        awk '$1 == "interface:" {print $2; exit}' <<<"$route_info"
    fi
}

tun_seen=false
for host in ya.ru www.gstatic.com www.youtube.com discord.com telegram.org gemini.google.com; do
    if result=$(curl -q --ipv4 --proxy '' --noproxy '*' --silent --show-error \
        --head --connect-timeout 5 --max-time 10 --output /dev/null \
        --write-out '%{http_code} %{remote_ip}' "https://$host/"); then
        read -r status destination <<<"$result"
        interface=$(route_interface "$destination")
        printf '[OK] %s · HTTP %s · %s · интерфейс %s\n' \
            "$host" "$status" "$destination" "${interface:-не определён}"
        if [[ "$interface" == utun* ]]; then tun_seen=true; fi
    else
        fail "$host — запрос HTTPS не завершился."
    fi
done
if ! "$tun_seen"; then
    fail 'Ни один HTTPS-запрос не показал системный маршрут через utun.'
fi

if "$expect_fake_ip"; then
    dns_destination=192.0.2.53
    dns_interface=$(route_interface "$dns_destination")
    if [[ "$dns_interface" != utun* ]]; then
        fail 'Нет маршрута через utun к тестовому адресу DNS.'
    elif ! command -v dig >/dev/null; then
        fail 'Для проверки перехвата DNS нужна команда dig.'
    else
        for protocol in udp tcp; do
            transport=+notcp
            if [[ "$protocol" == tcp ]]; then transport=+tcp; fi
            # A documentation-only destination makes a Fake-IP reply evidence of interception.
            if answer=$(dig "@$dns_destination" "vpn-check-$$.example.com." A \
                "$transport" +ignore +tries=1 +time=3 +short 2>&1) &&
                fake_ip=$(awk '/^198\.(18|19)\.[0-9]+\.[0-9]+$/ {print; found=1; exit} END {exit !found}' <<<"$answer"); then
                printf '[OK] DNS %s · перехват на %s · Fake-IP %s\n' "$protocol" "$dns_interface" "$fake_ip"
            else
                fail "DNS $protocol — не получен Fake-IP из 198.18.0.0/15."
                printf '%s\n' "${answer:-Ответ на запрос A пуст.}"
            fi
        done
    fi
else
    printf '[SKIP] Перехват DNS UDP/TCP проверяется с --expect-fake-ip для профиля с Fake-IP.\n'
fi

if "$interactive"; then
    for check in \
        'В трее открываются меню и окно серверов, работают фильтр и сортировка.' \
        'Одиночный и массовый пинг обновляют статус и результаты в окне серверов.' \
        'В «Подключение и трафик» правило, группа и выход ожидаемы для текущего пресета. Проверьте обычные соединения, пока они активны.'; do
        printf '%s [y/N/s=пропустить] ' "$check"
        read -r answer || answer=s
        case "$answer" in
            y|Y) printf '[OK] Подтверждено вручную.\n' ;;
            s|S) printf '[SKIP] Ручная проверка пропущена.\n' ;;
            *) fail 'Ручная проверка не пройдена.' ;;
        esac
    done
else
    printf '[SKIP] Для ручной проверки трея и правил запустите с --interactive.\n'
fi

printf 'Проверка завершена. Сбоев %d.\n' "$failures"
if [[ "$failures" -ne 0 ]]; then exit 1; fi

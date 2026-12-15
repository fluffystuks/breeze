#!/bin/bash
set -euo pipefail

mode=${1:-}
profile=
case $mode in
    --help)
        echo 'Использование: 7-Собрать-отчёт-проверок.command [--status-only | --meowz ПРОФИЛИ [ПАРАМЕТРЫ]]'
        exit 0 ;;
    --meowz)
        [[ $# -ge 2 && -d $2 ]] || { echo 'Укажите каталог тестовых профилей.' >&2; exit 2; }
        profile=$(cd "$2" && pwd -P)
        shift 2 ;;
    --status-only|'') [[ $# -le 1 ]] || exit 2 ;;
    *) exit 2 ;;
esac
[[ $(uname -s) == Darwin && $EUID -ne 0 ]] || {
    echo 'Запустите от обычного пользователя macOS.' >&2
    exit 1
}
cd "$(dirname "$0")/.."
if [[ -z $mode && -t 0 ]]; then
    echo 'Укажите каталог тестовых профилей для запуска MeowZ. Enter — собрать только диагностику.'
    read -r profile
    if [[ -n $profile ]]; then
        [[ -d $profile ]] || { echo 'Каталог профилей не найден.' >&2; exit 2; }
        profile=$(cd "$profile" && pwd -P)
        mode=--meowz
    fi
fi
umask 077
trial=$(mktemp -d /private/tmp/mihomo-check-report.XXXXXXXX)
report="$trial/report.txt"
echo "Сбор отчёта. Файл: $report"

present() {
    if [[ -e $2 ]]; then printf '%s: есть\n' "$1"; else printf '%s: отсутствует\n' "$1"; fi
}
job() {
    local service=$1
    if /bin/launchctl print "$service" >/dev/null 2>&1; then
        printf '%s: зарегистрирована\n' "$service"
    else
        printf '%s: не видна в текущем сеансе\n' "$service"
    fi
}
test_status() {
    local label=$1 result=0
    shift
    printf '\n%s\n' "$label"
    "$@" || result=$?
    printf 'Код выхода: %s\n' "$result"
}
{
    printf 'Отчёт MeowZ для macOS\n'
    date -u '+%Y-%m-%d %H:%M:%S UTC'
    sw_vers
    uname -m
    git rev-parse --short HEAD 2>/dev/null || true
    if [[ -n $(git status --porcelain 2>/dev/null) ]]; then
        echo 'В репозитории есть локальные изменения.'
    fi

    printf '\nВерсии и установка\n'
    helper=/Library/PrivilegedHelperTools/mihomo-lite
    prefix=/usr/local
    [[ ! -d /opt/homebrew ]] || prefix=/opt/homebrew
    present 'Нативный helper mihomo' "$helper/mihomo"
    present 'Helper MeowZ' "$helper/meowz"
    present 'Plist MeowZ' "$helper/meowz.plist"
    present 'Установка mihomo через Homebrew' "$prefix/opt/mihomo"
    present 'Нативный plist автозапуска mihomo' /Library/LaunchDaemons/io.mihomo-lite.core.plist
    present 'Маркер отключения автозапуска Homebrew' "$prefix/etc/mihomo/autostart.off"
    for binary in "$helper/mihomo" "$helper/meowz" "$prefix/bin/mihomo" MeowZ-Mac/VPN/meowz; do
        if [[ -f $binary ]]; then
            printf '%s\n' "${binary##*/}"
            /usr/bin/shasum -a 256 <"$binary"
        fi
    done

    printf '\nСлужбы, процессы и сеть\n'
    uid=$(id -u)
    for service in io.mihomo-lite.core io.mihomo-lite.meowz homebrew.mxcl.mihomo sh.brew.mihomo; do
        job "system/$service"
        job "gui/$uid/$service"
    done
    for name in mihomo meowz vpn; do
        if /usr/bin/pgrep -x "$name" >/dev/null; then
            printf '%s: процесс виден\n' "$name"
        else
            printf '%s: процесс не виден\n' "$name"
        fi
    done
    for family in inet inet6; do
        /sbin/route -n get "-$family" default 2>/dev/null |
            awk -v family="$family" '/interface:/ { print family " default interface: " $2 }' || true
    done
    /usr/sbin/scutil --dns | awk '/^resolver #[0-9]+/ {n++} END {print "Записей системного DNS: " n+0}'

    if [[ $mode != --status-only ]]; then
        export MIHOMO_DIR="$trial/isolated-config"
        mkdir "$MIHOMO_DIR"
        test_status 'Синтаксис скрипта этапа 4' bash -n MeowZ-Mac/6-Проверить-переключение.command
        if command -v cargo >/dev/null; then
            test_status 'Тесты клиента без TUN' cargo test --offline --locked --bin vpn
        else
            echo 'Тесты клиента пропущены. Cargo отсутствует в PATH.'
        fi
    fi

    printf '\nРезультаты, которые требует подтвердить живым прогоном\n'
    printf '%s\n' \
        'Смена IP и SERVFAIL: есть отдельный отчёт локального CONNECT.' \
        'Этап 4: реальный TUN, запуск и откат launchd/Homebrew — нужен отчёт №6 из VM.' \
        'Обновление подписки с открытым TCP и отказом после PUT — результата пока нет.' \
        'Полная перезагрузка при изменении правил — нужен реализованный путь и живой тест.' \
        'Автозапуск после перезагрузки, обновление и удаление MeowZ — нужен отдельный прогон.' \
        'Нативное меню и действия трея — нужен тест в графическом сеансе.' \
        'Обрыв VPN, SIGKILL, смена сети, сон, IPv6/QUIC/UDP — нужны результаты системной матрицы.'
} >"$report" 2>&1
result=0
if [[ $mode == --meowz ]]; then
    echo 'Остановите рабочий VPN и другие VPN перед прогоном. Понадобятся sudo и тестовая нода.'
    python=/Library/Frameworks/Python.framework/Versions/3.13/bin/python3
    if [[ ! -x $python ]]; then
        echo 'Для запуска нужен Python 3.13 из python.org, как в скрипте №3.' >&2
        exit 1
    fi
    if [[ $# -eq 0 ]]; then
        set -- --dns-only --app-probes
    fi
    sudo /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -EsB \
        experiments/meowz/smart_ru_ab.py compare "$profile" /dev/null MeowZ-Mac/VPN/meowz \
        "$trial/meowz-tun" --meowz-only "$@" || result=$?
    {
        printf '\nПрогон MeowZ с TUN. Код выхода: %s\n' "$result"
        if [[ -r $trial/meowz-tun/meowz-summary.json ]]; then
            cat "$trial/meowz-tun/meowz-summary.json"
        elif [[ -r $trial/meowz-tun/meowz/restore.json ]]; then
            cat "$trial/meowz-tun/meowz/restore.json"
        fi
        printf 'Подробности: %s/meowz-tun\n' "$trial"
    } >>"$report"
fi
echo "Готово: $report"
if [[ -t 1 ]]; then /usr/bin/open -R "$report" || true; fi
exit "$result"

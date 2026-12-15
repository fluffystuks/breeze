#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
if [[ $(uname -s) != Darwin || $EUID -eq 0 || $# -gt 1 ]]; then
    echo "Запустите от обычного пользователя macOS: bash $0 [каталог профилей]" >&2
    exit 2
fi
vpn_bin=$(command -v vpn)
python=/Library/Frameworks/Python.framework/Versions/3.13/bin/python3
mihomo_bin=$(command -v mihomo || true)
if [[ -x /Library/PrivilegedHelperTools/mihomo-lite/mihomo ]]; then
    mihomo_bin=/Library/PrivilegedHelperTools/mihomo-lite/mihomo
fi
umask 077
trial=$(mktemp -d /private/tmp/meowz-recovery.XXXXXXXX)
report="$trial/report.txt"
echo "Отчёт: $report"
profile=${1:-"$trial/profiles"}
if [[ $# -eq 0 ]]; then
    printf '%s\n' 'DOMAIN,api.ipify.org,DIRECT' >"$trial/rules.txt"
    MIHOMO_DIR="$trial" "$python" -EsB experiments/meowz/smart_ru_ab.py prepare \
        "$mihomo_bin" MeowZ-Mac/VPN/meowz "$profile" --rules "$trial/rules.txt"
fi
profile=$(cd "$profile" && pwd -P)
[[ -r $profile/meowz/config.yaml && -x MeowZ-Mac/VPN/meowz ]]
if ! /usr/bin/pgrep -x mihomo >/dev/null || /usr/bin/pgrep -x meowz >/dev/null; then
    echo 'Для проверки возврата сначала запустите обычный VPN на mihomo и остановите сторонние VPN.' >&2
    exit 1
fi
sudo -v
"$vpn_bin" off >>"$report" 2>&1
for ((attempt=0; attempt<50; attempt++)); do
    if ! /usr/bin/pgrep -x mihomo >/dev/null; then break; fi
    sleep 0.2
done
if /usr/bin/pgrep -x mihomo >/dev/null; then
    echo 'mihomo ещё работает. Прогон отменён.' | tee -a "$report"
    exit 1
fi

set +e
sudo /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -EsB \
    experiments/meowz/smart_ru_ab.py compare "$profile" /dev/null MeowZ-Mac/VPN/meowz \
    "$trial/meowz-tun" --meowz-only --dns-only --app-probes --simulate-readiness-failure
result=$?
set -e
echo "Код теста MeowZ: $result" >>"$report"
# Only restart the live VPN once the harness confirms network restoration.
if /usr/bin/pgrep -x meowz >/dev/null || ! "$python" -EsB -c '
import json, sys
with open(sys.argv[1]) as f:
    state = json.load(f)
sys.exit(not (state["restored"] and state["process_exit_code"] in (0, -15)))
' "$trial/meowz-tun/meowz/restore.json" >>"$report" 2>&1; then
    echo "Восстановление тестом не подтверждено. Отчёт: $report" >&2
    exit 1
fi
if [[ -r $trial/meowz-tun/meowz-summary.json ]]; then
    cat "$trial/meowz-tun/meowz-summary.json" >>"$report"
fi
"$vpn_bin" on --no-update >>"$report" 2>&1
for ((attempt=0; attempt<50; attempt++)); do
    if /usr/bin/pgrep -x mihomo >/dev/null; then break; fi
    sleep 0.2
done
if ! /usr/bin/pgrep -x mihomo >/dev/null; then
    echo 'Не подтверждён запуск mihomo.' | tee -a "$report"
    exit 1
fi
"$vpn_bin" status >>"$report" 2>&1
cat "$report"
echo "Готово: $report"
exit "$result"

# Sourced by check-client-tun-macos.sh after the isolated handover.
tray_step() {
    local instruction=$1 condition=$2 attempt
    echo "В новой иконке тестового VPN выберите «${instruction}». Ожидаю до 120 с."
    for ((attempt=0; attempt<120; attempt++)); do
        kill -0 "$tray_pid" || return 1
        if "$condition" 2>/dev/null; then
            echo "$instruction — подтверждено"
            return 0
        fi
        sleep 1
    done
    echo "Не подтверждено: $instruction. Журнал: $trial/tray.log"
    return 1
}

selected_a() {
    api proxies | "$python" -EsB -c '
import json, sys
assert json.load(sys.stdin)["proxies"]["Smoke"]["now"] == "smoke-a"
'
}

updated_rules() {
    api rules | grep -Fq 'updated.smoke.invalid' &&
        grep -Fq 'updated.smoke.invalid' "$profile/config.yaml"
}

tray_stopped() {
    ! /usr/bin/pgrep -x meowz >/dev/null && ! /bin/launchctl print "$job" >/dev/null 2>&1
}

tray_started() {
    /bin/launchctl print "$job" >/dev/null && /usr/bin/pgrep -x meowz >/dev/null &&
        api version >/dev/null
}

autostart_snapshot() {
    local file
    for file in /Library/LaunchDaemons/{io.mihomo-lite.core,io.mihomo-lite.meowz,homebrew.mxcl.mihomo,sh.brew.mihomo}.plist; do
        if [[ -f $file ]]; then
            /usr/bin/shasum -a 256 "$file"
        else
            echo "absent $file"
        fi
    done
    /bin/launchctl print-disabled system | awk '/mihomo/' | sort
}

check_tray() {
    touch "$profile/update-check.off"
    sudo -v
    MIHOMO_DIR="$profile" "$test_vpn" tray run >"$trial/tray.log" 2>&1 &
    tray_pid=$!
    tray_step 'Сменить сервер (Smoke) → smoke-a' selected_a
    echo 2 >"$trial/subscription-version"
    tray_step 'Обновить подписку' updated_rules
    selected_a
    sudo -v
    tray_step 'Выключить VPN (vpn off)' tray_stopped
    tray_step 'Подключиться (vpn on)' tray_started
    kill "$tray_pid"
    wait "$tray_pid" || true
    tray_pid=
    echo 'Действия трея: PASS'

    run_client core mihomo
    /bin/launchctl print "$mihomo_job" >"$trial/tray-return.txt"
    run_client status | grep -F 'Статус: ВКЛЮЧЁН (mihomo)'
    # Exercise candidate failure with an atomic replacement inside the test helper only.
    sudo /usr/bin/install -o root -g wheel -m 755 /usr/bin/false "$helper/candidate"
    sudo /bin/mv "$helper/candidate" "$helper/meowz"
    if run_client core meowz >"$trial/bad-candidate.log" 2>&1; then
        echo 'Ошибочная сборка неожиданно принята'
        return 1
    fi
    grep -F 'Ядро отклонило конфигурацию' "$trial/bad-candidate.log"
    run_client status | grep -F 'Статус: ВКЛЮЧЁН (mihomo)'
    sudo /usr/bin/install -o root -g wheel -m 755 "$bundle" "$helper/candidate"
    [[ $(/usr/bin/shasum -a 256 "$helper/candidate" | cut -d ' ' -f1) == "$expected" ]]
    sudo /bin/mv "$helper/candidate" "$helper/meowz"
    run_client core meowz
    tray_started
    run_client off
    tray_stopped
    echo 'Отклонение неисправной сборки и возврат тестового helper скриптом: PASS'
}

tun_probe() {
    /sbin/route -n get 192.0.2.1 | grep -E 'interface: utun[0-9]+'
    "$python" -EsB - "$1" <<'PYPROBE'
import socket
import sys
expected = sys.argv[1]
try:
    with socket.create_connection(("192.0.2.1", 443), timeout=5) as stream:
        stream.sendall(b"check\n")
        response = stream.makefile("rb").readline(64)
except OSError as error:
    if expected != "blocked":
        raise
    print("После обрыва тестового прокси:", type(error).__name__)
else:
    if expected == "blocked":
        if response:
            raise RuntimeError("После отказа прокси пришли данные")
        print("После обрыва тестового прокси получен EOF")
    elif response != b"smoke-b\n":
        raise RuntimeError("Нет ожидаемого ответа через TUN")
    else:
        print("TCP через TUN → smoke-b: PASS")
PYPROBE
}

network_step() {
    local phase=$1 instruction=$2 answer
    echo "$instruction Затем нажмите Enter. Введите s для пропуска."
    read -r answer
    if [[ -n $answer ]]; then
        echo "$phase: SKIP"
        network_result=1
        return
    fi
    snapshot "$phase"
    check_selection
    comm -13 "$trial/before-interfaces" "$trial/$phase-interfaces" | grep '^utun'
    run_client ping Smoke | grep -E '^\* +[0-9]+\. +[1-9][0-9]* ms +smoke-b$'
    tun_probe connected
    echo "$phase: пользователь подтвердил действие, API и локальный пинг доступны"
}

check_network() {
    echo 'Для ручных шагов действует синтетический профиль с MATCH,REJECT.'
    tun_probe connected
    network_step sleep 'Усыпите Mac и разбудите его.'
    network_step changed 'Переключитесь на другую сеть.'
    network_step original 'Вернитесь в исходную сеть и дождитесь её подключения.'
    sudo -v
    run_client ping Smoke | grep -E '^\* +[0-9]+\. +[1-9][0-9]* ms +smoke-b$'
    kill "$fixture_pid"
    wait "$fixture_pid" || true
    fixture_pid=
    run_client ping Smoke | tee "$trial/disconnected.txt"
    grep -E '^\* +[0-9]+\. +timeout +smoke-b$' "$trial/disconnected.txt"
    check_selection
    tun_probe blocked
    echo 'При остановке локального прокси получен timeout, выбор сохранён.'
    echo 'Для проверки SIGKILL только тестового MeowZ введите kill. Enter пропускает шаг.'
    local answer attempt
    read -r answer
    if [[ $answer != kill ]]; then
        echo 'SIGKILL: SKIP'
        network_result=1
        run_client off
        return
    fi
    sudo -v
    /bin/launchctl print "$job" >"$trial/pre-kill.txt"
    grep -F "$helper/meowz" "$trial/pre-kill.txt"
    sudo /bin/launchctl kill SIGKILL "$job"
    for ((attempt=0; attempt<30; attempt++)); do
        if ! /usr/bin/pgrep -x meowz >/dev/null; then break; fi
        sleep 0.3
    done
    if /usr/bin/pgrep -x meowz >/dev/null; then return 1; fi
    snapshot after
    if same_network; then
        echo 'После SIGKILL снимки сети совпали до очистки.'
    else
        echo 'После SIGKILL сеть отличается, запускается штатная очистка стенда.'
        network_result=1
    fi
    for entry in dns inet inet6 interfaces; do
        cp "$trial/after-$entry" "$trial/killed-$entry"
    done
}

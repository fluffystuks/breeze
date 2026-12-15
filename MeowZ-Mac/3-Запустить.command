#!/bin/bash
set -eu
cd "$(dirname "$0")"
python=/Library/Frameworks/Python.framework/Versions/3.13/bin/python3
usage() {
    echo 'Использование: ./3-Запустить.command [--check | --probe | --compare [--input] | --working | --ab ПРОФИЛИ [ПАРАМЕТРЫ]]' >&2
    exit 2
}

case "${1-}" in
  --ab)
    if [[ -z "${2-}" ]]; then
      echo 'Для --ab укажи путь к папке профилей первым параметром.' >&2
      exit 2
    fi
    if [[ ! -d "$2" ]]; then
      printf 'Папка профилей не найдена: %s\n' "$2" >&2
      exit 2
    fi
    profiles="$2"
    shift 2
    mihomo=/opt/homebrew/bin/mihomo
    [[ -x "$mihomo" ]] || mihomo=/usr/local/bin/mihomo
    trial="$(mktemp -d /private/tmp/smart-ru-tun.XXXXXXXX)"
    echo 'Перед A/B останови рабочий VPN командой vpn off и отключи другие VPN.'
    launcher=(sudo /usr/bin/env)
    for arg in "$@"; do
      if [[ "$arg" == --preflight-only || "$arg" == --help ]]; then
        launcher=(/usr/bin/env)
        break
      fi
    done
    exec "${launcher[@]}" PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -EsB \
      ../experiments/meowz/smart_ru_ab.py compare "$profiles" "$mihomo" VPN/meowz \
      "$trial/report" "$@"
    ;;
  --compare)
    if [[ $# -gt 2 || ( $# -eq 2 && "$2" != "--input" ) ]]; then
        usage
    fi
    shift
    exec /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -IB VPN/mac.py compare "$@"
    ;;
  --check|--probe|--working)
    [[ $# -eq 1 ]] || usage
    exec /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -IB VPN/mac.py "${1#--}"
    ;;
  "")
    [[ $# -eq 0 ]] || usage
    echo 'Останови другие VPN и выполни vpn off. Для возврата открой 2-Восстановить.command.'
    exec sudo /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C "$python" -IB VPN/mac.py start
    ;;
  *)
    usage
    ;;
esac

#!/bin/bash
set -eu
cd "$(dirname "$0")"
if [[ $# -gt 1 || ( $# -eq 1 && "$1" != --dns-only ) ]]; then
    echo 'Использование: ./2-Восстановить.command [--dns-only]' >&2
    exit 2
fi
sudo /usr/bin/env PATH=/usr/bin:/bin:/usr/sbin:/sbin LC_ALL=C /Library/Frameworks/Python.framework/Versions/3.13/bin/python3 -IB VPN/mac.py restore
if [[ ${1-} == --dns-only ]]; then
    exit 0
fi
"$HOME/.local/bin/vpn" on --no-update
"$HOME/.local/bin/vpn" status

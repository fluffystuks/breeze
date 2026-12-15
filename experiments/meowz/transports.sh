#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
umask 077
D=$(mktemp -d /private/tmp/meowz-transport.XXXXXXXX)
export MIHOMO_DIR="$D/client"
mkdir "$MIHOMO_DIR"
curl_bin="$(brew --prefix curl)/bin/curl"
if [[ ! -x "$curl_bin" ]]; then
    brew install curl
fi
if ! "$curl_bin" -V | grep -qw HTTP3; then
    echo 'Установленный Homebrew curl без HTTP3. Проверьте brew upgrade curl.' >&2
    exit 1
fi
printf '%s\n' 'DOMAIN,api.ipify.org,DIRECT' > "$D/rules.txt"
mihomo=/opt/homebrew/bin/mihomo
[[ -x "$mihomo" ]] || mihomo=/usr/local/bin/mihomo
/Library/Frameworks/Python.framework/Versions/3.13/bin/python3 -EsB experiments/meowz/smart_ru_ab.py prepare \
    "$mihomo" MeowZ-Mac/VPN/meowz "$D/profiles" --rules "$D/rules.txt"
exec ./MeowZ-Mac/3-Запустить.command --ab "$D/profiles" --transports --curl "$curl_bin"

#!/bin/bash
# Stage the tested arm64 helper only. Never bootstrap it or enable autostart.
set -euo pipefail
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || exit 1
case "${1:-}" in
  --check|'') ;;
  *) echo "Usage: $0 [--check]" >&2; exit 2 ;;
esac
helper=/Library/PrivilegedHelperTools/mihomo-lite
cfg=/usr/local/etc/mihomo
if [[ -d /opt/homebrew ]]; then cfg=/opt/homebrew/etc/mihomo; fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$(dirname "$0")/../../MeowZ-Mac/VPN/meowz" "$work/meowz"
expected=be9324ea079742cab85e63d561b60100065630639ac73c07c66d9e996f1b82cd
[[ $(shasum -a 256 "$work/meowz" | cut -d ' ' -f1) == "$expected" ]] || {
  echo "MeowZ: SHA-256 не совпадает" >&2
  exit 1
}
cat > "$work/meowz.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>io.mihomo-lite.meowz</string>
<key>ProgramArguments</key><array>
<string>$helper/meowz</string>
<string>-d</string><string>$cfg/meowz</string>
<string>-f</string><string>$cfg/meowz/config.yaml</string>
</array>
<key>RunAtLoad</key><true/>
</dict></plist>
EOF
/usr/bin/plutil -lint "$work/meowz.plist"
if [[ ${1:-} == --check ]]; then exit 0; fi
if /bin/launchctl print system/io.mihomo-lite.meowz >/dev/null 2>&1; then
  echo "Перед установкой остановите службу MeowZ" >&2
  exit 1
fi
sudo mkdir -p "$helper"
sudo install -o root -g wheel -m 755 "$work/meowz" "$helper/meowz"
sudo install -o root -g wheel -m 644 "$work/meowz.plist" "$helper/meowz.plist"

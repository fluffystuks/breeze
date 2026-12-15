#!/bin/bash
# Stage the tested arm64 helper only. Never bootstrap it or enable autostart.
set -euo pipefail
[[ $(uname -s) == Darwin ]] || exit 1
[[ $(uname -m) == arm64 || ${1:-} == --verified ]] || exit 1
case "${1:-}" in
  --check|'') ;;
  --verified) [[ $# == 3 && $3 =~ ^[a-fA-F0-9]{64}$ ]] || exit 2 ;;
  *) echo "Usage: $0 [--check]" >&2; exit 2 ;;
esac
helper=/Library/PrivilegedHelperTools/mihomo-lite
cfg=/usr/local/etc/mihomo
if [[ -d /opt/homebrew ]]; then cfg=/opt/homebrew/etc/mihomo; fi
work=$(mktemp -d)
stage=
cleanup() {
  if [[ -n $stage ]]; then sudo /bin/rm -rf "$stage"; fi
  /bin/rm -rf "$work"
}
trap cleanup EXIT
if [[ ${1:-} == --verified ]]; then
  cp "$2" "$work/meowz"
  expected=$(printf '%s' "$3" | tr A-F a-f)
else
  cp "$(dirname "$0")/../../MeowZ-Mac/VPN/meowz" "$work/meowz"
  expected=be9324ea079742cab85e63d561b60100065630639ac73c07c66d9e996f1b82cd
fi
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
require_stopped() {
  if /bin/launchctl print system/io.mihomo-lite.meowz >/dev/null 2>&1 ||
      /usr/bin/pgrep -x meowz >/dev/null; then
    echo "Перед установкой остановите MeowZ" >&2
    exit 1
  fi
}
require_stopped
sudo /bin/mkdir -p "$helper"
stage=$(sudo /usr/bin/mktemp -d "$helper/.meowz-install.XXXXXXXX")
sudo /usr/bin/install -o root -g wheel -m 755 "$work/meowz" "$stage/meowz"
sudo /usr/bin/install -o root -g wheel -m 644 "$work/meowz.plist" "$stage/meowz.plist"
require_stopped
sudo /bin/mv -f "$stage/meowz.plist" "$helper/meowz.plist"
sudo /bin/mv -f "$stage/meowz" "$helper/meowz"

#!/bin/bash
set -euo pipefail

helper=/Library/PrivilegedHelperTools/mihomo-lite
core=/opt/homebrew/Cellar/mihomo/1.19.35/bin/mihomo
cfg=/opt/homebrew/etc/mihomo
rule=/private/etc/sudoers.d/mihomo-lite-local
login=$(/usr/bin/id -un)
vpn="$HOME/.local/bin/vpn"
export PATH=/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin

if [[ ! "$login" =~ ^[a-zA-Z0-9._-]+$ || ! -x "$core" || ! -x "$vpn" ||
      ! -f "$cfg/config.yaml" || "${MIHOMO_DIR:-$cfg}" != "$cfg" ]]; then
    echo 'Установленная версия или каталог mihomo отличаются от ожидаемых.' >&2
    exit 1
fi
if [[ -e "$helper" || -e "$rule" ]]; then
    echo 'Штатная служба или правило уже присутствуют. Повторная установка остановлена.' >&2
    exit 1
fi

if /usr/bin/pgrep -x meowz >/dev/null; then
    echo 'Останови MeowZ и выполни восстановление перед установкой.' >&2
    exit 1
fi

umask 077
work=$(/usr/bin/mktemp -d)
trap '/bin/rm -rf "$work"' EXIT
cat > "$work/service.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>io.mihomo-lite.core</string>
<key>ProgramArguments</key><array>
<string>$helper/mihomo</string><string>-d</string><string>$cfg</string>
</array>
<key>EnvironmentVariables</key><dict>
<key>GOGC</key><string>50</string><key>GOMEMLIMIT</key><string>64MiB</string>
</dict>
<key>RunAtLoad</key><true/>
</dict></plist>
EOF
cat > "$work/sudoers" <<EOF
$login ALL=(root) NOPASSWD: /bin/launchctl bootstrap system $helper/service.plist, /bin/launchctl kickstart system/io.mihomo-lite.core, /bin/launchctl bootout system/io.mihomo-lite.core
EOF
/usr/bin/plutil -lint "$work/service.plist"
/usr/bin/sudo -v
/usr/bin/sudo /usr/sbin/visudo -c -f "$work/sudoers"
if /usr/bin/pgrep -x mihomo >/dev/null || /bin/launchctl print system/homebrew.mxcl.mihomo >/dev/null 2>&1; then
    "$vpn" off
fi
if /usr/bin/pgrep -x mihomo >/dev/null || /bin/launchctl print system/homebrew.mxcl.mihomo >/dev/null 2>&1; then
    echo 'Homebrew-служба mihomo ещё активна.' >&2
    exit 1
fi
/usr/bin/sudo /usr/bin/install -d -o root -g wheel -m 755 "$helper"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 755 "$core" "$helper/mihomo"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 644 "$work/service.plist" "$helper/service.plist"
/usr/bin/sudo /usr/bin/install -o root -g wheel -m 440 "$work/sudoers" "$rule"
/usr/bin/sudo /usr/sbin/visudo -c
/usr/bin/sudo -k -n /bin/launchctl bootstrap system "$helper/service.plist"
"$vpn" status

# Replace only the executable. Keep the existing service and login settings.
set -euo pipefail
shift # --verified
cd /Library/PrivilegedHelperTools/mihomo-lite
job=system/io.mihomo-lite.meowz
stage=$(/usr/bin/mktemp -d ./.replace.XXXXXXXX)
cleanup() { /bin/rm -rf "$stage"; }
trap cleanup EXIT
if [[ $1 == rollback ]]; then
  /bin/cp -p meowz.previous "$stage/new"
else
  /usr/bin/install -o root -g wheel -m 755 "$1" "$stage/new"
fi
[[ $(/usr/bin/shasum -a 256 "$stage/new" | /usr/bin/cut -d ' ' -f1) == "$2" ]] || exit 1
if [[ $1 != rollback ]]; then
  /bin/launchctl print "$job" >/dev/null
  /bin/ln meowz "$stage/previous"
  if [[ ! meowz -ef meowz.previous ]]; then
    /bin/mv -f "$stage/previous" meowz.previous
  fi
  if [[ ${next_start:-0} == 1 ]]; then
    /bin/mv -f "$stage/new" meowz
    exit 0
  fi
fi
if /bin/launchctl print "$job" >/dev/null 2>&1; then
  /bin/launchctl bootout "$job"
fi
for ((i=0;i<100;i++)); do
  /usr/bin/pgrep -x meowz >/dev/null || break
  /bin/sleep 0.1
done
if /usr/bin/pgrep -x meowz >/dev/null; then exit 1; fi
if ! /bin/mv -f "$stage/new" meowz; then
  /bin/launchctl bootstrap system "$PWD/meowz.plist"
  exit 1
fi
if ! /bin/launchctl bootstrap system "$PWD/meowz.plist"; then
  /bin/cp -p meowz.previous "$stage/old"
  /bin/mv -f "$stage/old" meowz
  /bin/launchctl bootstrap system "$PWD/meowz.plist"
  exit 1
fi

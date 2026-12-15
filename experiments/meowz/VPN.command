#!/bin/bash
set -eu
cd "$(dirname "$0")"
case "$(/usr/sbin/sysctl -n hw.model)" in
  VirtualMac*) ;;
  *) echo "Только для изолированной macOS VM (VirtualMac)."; exit 1 ;;
esac
export P0_GUEST=disposable
/usr/bin/sudo /usr/bin/env P0_GUEST=disposable "$(command -v python3)" -IB -c 'import sys; sys.path.insert(0,"experiments/meowz"); import switch; switch.main()'

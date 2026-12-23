#!/usr/bin/env bash
set -euo pipefail

OS="$(uname -s)"
ARCH="$(uname -m)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT
GITHUB_REPO="fluffystuks/mihomo-lite"

check_sha() {
  local actual
  if command -v sha256sum >/dev/null; then
    actual="$(sha256sum "$1")"
  else
    actual="$(shasum -a 256 "$1")"
  fi
  [ "${actual%% *}" = "$2" ] || { echo "Ошибка SHA-256: $1" >&2; exit 1; }
}

case "$OS:$ARCH" in
  Darwin:arm64|Darwin:aarch64) ASSET="mihomo-lite-darwin-arm64" ;;
  Linux:x86_64|Linux:amd64)    ASSET="mihomo-lite-linux-amd64" ;;
  Linux:aarch64|Linux:arm64)   ASSET="mihomo-lite-linux-arm64" ;;
  *)
    echo "Неподдерживаемая платформа: $OS ($ARCH)"
    exit 1
    ;;
esac

if [ "$OS" = "Darwin" ]; then
  BIN_DIR="$HOME/.local/bin"
  mkdir -p "$BIN_DIR"
  MIHOMO_DIR="/usr/local/etc/mihomo"
  if [ -d /opt/homebrew ]; then MIHOMO_DIR="/opt/homebrew/etc/mihomo"; fi
  HELPER=/Library/PrivilegedHelperTools/mihomo-lite
elif [ "$OS" = "Linux" ]; then
  MIHOMO_DIR="/etc/mihomo"
  BIN_DIR="/usr/local/bin"

  if ! command -v mihomo >/dev/null 2>&1; then
    TAG=v1.19.35
    echo "Устанавливаю mihomo $TAG с GitHub Releases..."
    case "$ARCH" in
      x86_64|amd64)
        ASSET_ARCH=linux-amd64-compatible
        EXPECTED_SHA=798912cbd19709af3851cfa774870c60750f6475d78dbf3379b56c68cd81ed6f ;;
      aarch64|arm64)
        ASSET_ARCH=linux-arm64
        EXPECTED_SHA=c905e5b269be631c0b0335ea23e26693d168f01ffc6bedcd818f6e7fa86fcf94 ;;
    esac
    ASSET_NAME="mihomo-${ASSET_ARCH}-${TAG}.gz"
    DL_URL="https://github.com/MetaCubeX/mihomo/releases/download/${TAG}/${ASSET_NAME}"
    TMP_GZ="$TMP_DIR/mihomo.gz"
    curl -fsSL --retry 2 "$DL_URL" -o "$TMP_GZ"
    check_sha "$TMP_GZ" "$EXPECTED_SHA"
    gzip -t "$TMP_GZ" || { echo "Ошибка: скачанный архив повреждён ($DL_URL)"; rm -f "$TMP_GZ"; exit 1; }
    gzip -d "$TMP_GZ"
    chmod +x "${TMP_GZ%.gz}"
    "${TMP_GZ%.gz}" -v >/dev/null 2>&1 || { echo "Ошибка: бинарник mihomo не запускается"; rm -f "${TMP_GZ%.gz}"; exit 1; }
    sudo install -m 755 "${TMP_GZ%.gz}" /usr/local/bin/mihomo
    rm -f "${TMP_GZ%.gz}"
    echo "Установлен: /usr/local/bin/mihomo ($TAG)"
  fi

  MIHOMO_BIN="$(command -v mihomo)"
  if [ ! -e "$MIHOMO_DIR" ]; then
    sudo install -d -m 700 -o "$(id -u)" "$MIHOMO_DIR"
  elif [ ! -w "$MIHOMO_DIR" ]; then
    echo "Нет прав на запись в $MIHOMO_DIR. Проверьте владельца существующей конфигурации." >&2
    exit 1
  fi

  sudo tee /etc/systemd/system/mihomo.service >/dev/null <<EOF
# Installed by mihomo-lite
[Unit]
Description=mihomo daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
Environment=GOGC=50 GOMEMLIMIT=64MiB
ExecStart=$MIHOMO_BIN -d $MIHOMO_DIR -f $MIHOMO_DIR/config.yaml
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
EOF
  sudo systemctl daemon-reload
  echo "Создан systemd-сервис: mihomo.service"
fi

# Install mihomo-lite binary (vpn)
TMP_VPN="$TMP_DIR/vpn"
BASE="https://github.com/$GITHUB_REPO/releases/latest/download"
if [[ "${1:-}" == --develop ]]; then
  BASE="https://github.com/$GITHUB_REPO/releases/download/develop"
fi
curl -fsSL --retry 2 "$BASE/SHA256SUMS.txt" -o "$TMP_DIR/sums"

choose_linux_tray() {
  local answer
  case "${MIHOMO_LINUX_TRAY:-auto}" in
    1) return 0 ;;
    auto) ;;
    *) return 1 ;;
  esac
  [[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" && -t 2 ]] || return 1
  awk -v a="$ASSET-tray" '$2 == a {found=1} END {exit !found}' "$TMP_DIR/sums" || return 1
  # stdin may contain this script (curl | bash).
  if { read -r -p "Установить версию с треем (GTK 3 и AppIndicator)? [y/N] " answer </dev/tty; }; then
    case "$answer" in [yY]|[yY][eE][sS]|д|Д|да|Да|ДА) return 0 ;; esac
  fi
  return 1
}

download_client() {
  local expected
  expected="$(awk -v a="$1" '$2 == a {print $1}' "$TMP_DIR/sums")"
  [[ -n "$expected" ]] || { echo "В релизе отсутствует $1" >&2; exit 1; }
  curl -fsSL --retry 2 "$BASE/$1" -o "$TMP_VPN"
  check_sha "$TMP_VPN" "$expected"
}

if [[ "$OS" == Linux ]] && choose_linux_tray; then
  download_client "$ASSET-tray"
  chmod +x "$TMP_VPN"
  if "$TMP_VPN" version >/dev/null; then
    echo "После установки запустите трей командой vpn tray on"
  elif [[ "${MIHOMO_LINUX_TRAY:-auto}" == 1 ]]; then
    echo "Не удалось запустить сборку с треем. Проверьте библиотеки GTK 3, AppIndicator и libxdo." >&2
    exit 1
  else
    echo "Сборка с треем не запускается. Устанавливаю консольную версию." >&2
    download_client "$ASSET"
  fi
else
  download_client "$ASSET"
fi

if [ "$OS" = Darwin ]; then
  if [ ! -x "$HELPER/mihomo" ] && [ ! -x /opt/homebrew/bin/mihomo ] && [ ! -x /usr/local/bin/mihomo ]; then
    case "$ARCH" in
      arm64|aarch64) core=arm64; sha=82964a173f0c8741e22cf361dd9b78da1e8840c02ec0a1af6b5aa849a684aed7 ;;
      *) core=amd64-compatible; sha=59d6ff6d2e9d38ea5716e430edb400c3492eafb4e9e3eda6b3d933dd5f6f6147 ;;
    esac
    curl -fsSL --retry 2 "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.35/mihomo-darwin-$core-v1.19.35.gz" -o "$TMP_DIR/core.gz"
    check_sha "$TMP_DIR/core.gz" "$sha"
    gzip -dc "$TMP_DIR/core.gz" > "$TMP_DIR/mihomo"
    cat > "$TMP_DIR/service.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>io.mihomo-lite.core</string>
<key>EnvironmentVariables</key><dict>
<key>GOGC</key><string>50</string>
<key>GOMEMLIMIT</key><string>64MiB</string>
</dict>
<key>ProgramArguments</key><array>
<string>$HELPER/mihomo</string><string>-d</string><string>$MIHOMO_DIR</string>
</array>
<key>RunAtLoad</key><true/>
</dict></plist>
EOF
    plutil -lint "$TMP_DIR/service.plist"
    sudo mkdir -p "$HELPER"
    sudo install -o root -g wheel -m 644 "$TMP_DIR/service.plist" "$HELPER/service.plist"
    sudo install -o root -g wheel -m 755 "$TMP_DIR/mihomo" "$HELPER/mihomo"
  fi
  if [ ! -d "$MIHOMO_DIR" ]; then
    sudo install -d -m 700 -o "$(id -u)" "$MIHOMO_DIR"
  fi
fi

TARGET_VPN="$BIN_DIR/vpn"
if [ -w "$BIN_DIR" ]; then
  install -m 755 "$TMP_VPN" "$TARGET_VPN"
else
  sudo install -m 755 "$TMP_VPN" "$TARGET_VPN"
fi
rm -f "$TMP_VPN"
echo "Установлен: $TARGET_VPN"
if [ "${MIHOMO_INSTALL_MEOWZ:-0}" = 1 ]; then
  "$TARGET_VPN" upgrade meowz
fi

if [[ "$OS" == Darwin ]] && { [[ -x "$HELPER/mihomo" ]] || [[ -x "$HELPER/meowz" ]]; }; then
  vpn_uid="$(/usr/bin/id -u)"
  if [[ "$vpn_uid" != 0 ]] && /usr/bin/id -Gn | /usr/bin/grep -qw admin; then
    # Keep the grant tied to the administrator who installed the client.
    /usr/bin/sudo /bin/bash -s -- "$vpn_uid" <<'SUDOERS'
set -euo pipefail
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
export LC_ALL=C

helper=/Library/PrivilegedHelperTools/mihomo-lite
for path in /Library /Library/PrivilegedHelperTools "$helper" \
    "$helper/service.plist" "$helper/mihomo" "$helper/meowz.plist" "$helper/meowz"; do
  [[ ! -L "$path" ]] || exit 1
  [[ -e "$path" ]] || continue
  read -r owner mode < <(stat -f '%u %Lp' "$path")
  if [[ "$owner" != 0 ]] || (( (8#$mode & 022) != 0 )) ||
      ls -lde "$path" | awk 'NR > 1 {acl=1} END {exit !acl}'; then
    echo "Недостаточно защищён системный путь: $path" >&2
    exit 1
  fi
done

rules=/private/etc/sudoers.d/mihomo-lite-vpn
stage="$(mktemp -d /private/etc/sudoers.d/.mihomo-lite.XXXXXXXX)"
trap 'rm -rf "$stage"' EXIT
# Only transfer an existing login service. No caller-supplied path or plist.
cat > "$stage/move-startup" <<'MOVE_STARTUP'
#!/bin/bash -p
set -euo pipefail
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
umask 077
cd /Library/PrivilegedHelperTools/mihomo-lite
[[ $# == 1 ]] || exit 2
core=/Library/LaunchDaemons/io.mihomo-lite.core.plist
meow=/Library/LaunchDaemons/io.mihomo-lite.meowz.plist
case "$1" in
  mihomo) old=$meow; dest=$core; source=service.plist ;;
  meowz) old=$core; dest=$meow; source=meowz.plist ;;
  *) exit 2 ;;
esac
[[ -f "$old" && ! -L "$old" && ! -e "$dest" && ! -L "$dest" ]] || exit 1
[[ -f "$source" && ! -L "$source" ]] || exit 1
read -r owner mode < <(/usr/bin/stat -f '%u %Lp' "$source")
[[ "$owner" == 0 ]] && (( (8#$mode & 022) == 0 )) || exit 1
tmp=$(/usr/bin/mktemp -d ./.startup.XXXXXXXX)
trap '/bin/rm -rf "$tmp"' EXIT
/bin/cp "$source" "$tmp/job"
online=$(cat <<'ONLINE'
online() {
    code=$(/usr/bin/curl -q --noproxy '*' --silent --max-time 4 \
        --output /dev/null --write-out '%{http_code}' \
        https://www.gstatic.com/generate_204)
    [ "$?" -eq 0 ] && [ "$code" = 204 ]
}

# With no arguments this is a single probe for the tray.
if [ "$#" -eq 0 ]; then
    online
    exit "$?"
fi

autostart_plist=$1
shift
delay=3
while [ -f "$autostart_plist" ]; do
    if online; then
        [ -f "$autostart_plist" ] || exit 0
        exec "$@"
    fi
    /bin/sleep "$delay"
    delay=$((delay * 2))
    if [ "$delay" -gt 60 ]; then delay=60; fi
done
ONLINE
)
for arg in "$dest" mihomo-lite-autostart "$online" -c /bin/sh; do
  /usr/bin/plutil -insert ProgramArguments.0 -string "$arg" -- "$tmp/job"
done
/usr/bin/plutil -lint "$tmp/job" >/dev/null
/usr/sbin/chown root:wheel "$tmp/job"
/bin/chmod 644 "$tmp/job"
if [[ "$1" == meowz ]]; then
  /bin/launchctl enable system/io.mihomo-lite.meowz
fi
# Publish without overwriting an existing job; roll back if removal fails.
/bin/ln "$tmp/job" "$dest"
if ! /bin/rm "$old"; then
  /bin/rm "$dest"
  exit 1
fi
MOVE_STARTUP
/bin/bash -n "$stage/move-startup"
/usr/bin/install -o root -g wheel -m 755 "$stage/move-startup" "$helper/move-startup"
cat > "$stage/rules" <<RULES
#$1 ALL=(root) NOPASSWD: NOSETENV: /bin/launchctl bootstrap system $helper/service.plist
#$1 ALL=(root) NOPASSWD: NOSETENV: /bin/launchctl kickstart system/io.mihomo-lite.core
#$1 ALL=(root) NOPASSWD: NOSETENV: /bin/launchctl bootout system/io.mihomo-lite.core
#$1 ALL=(root) NOPASSWD: NOSETENV: /bin/launchctl bootstrap system $helper/meowz.plist
#$1 ALL=(root) NOPASSWD: NOSETENV: /bin/launchctl bootout system/io.mihomo-lite.meowz
#$1 ALL=(root) NOPASSWD: NOSETENV: $helper/move-startup mihomo
#$1 ALL=(root) NOPASSWD: NOSETENV: $helper/move-startup meowz
RULES
chown root:wheel "$stage/rules"
chmod 0440 "$stage/rules"
visudo -cf "$stage/rules"
visudo -c >/dev/null
if [[ -f "$rules" ]]; then
  cp -p "$rules" "$stage/previous"
fi
mv -f "$stage/rules" "$rules"
if ! visudo -c | grep -Fx -e "$rules: parsed OK" -e "${rules#/private}: parsed OK" >/dev/null; then
  if [[ -f "$stage/previous" ]]; then
    mv -f "$stage/previous" "$rules"
  else
    rm -f "$rules"
  fi
  echo "Не удалось подключить правило sudo для VPN" >&2
  exit 1
fi
SUDOERS
  fi
fi

case "${SHELL:-}" in
  */zsh)
    SHELL_RC="$HOME/.zshrc"
    COMP_LINE='eval "$(vpn completions zsh)"'
    ;;
  *)
    SHELL_RC="$HOME/.bashrc"
    COMP_LINE='eval "$(vpn completions bash)"'
    ;;
esac

if [ "$OS" = Darwin ] && ! grep -qF 'export PATH="$HOME/.local/bin:$PATH"' "$SHELL_RC" 2>/dev/null; then
  printf '\n%s\n' 'export PATH="$HOME/.local/bin:$PATH"' >> "$SHELL_RC"
fi
if ! grep -qF "vpn completions" "$SHELL_RC" 2>/dev/null; then
  printf '\n%s\n' "$COMP_LINE" >> "$SHELL_RC"
  echo "Добавлено автодополнение в $SHELL_RC"
fi

echo "Готово! Выполните:"
echo "  source $SHELL_RC"
if [ "$OS" = Darwin ]; then
  echo "  vpn tray on"
  echo "При первом запуске настройте подписку в окне приложения."
else
  echo "  vpn add <ссылка_на_подписку>"
  echo "  vpn on"
fi

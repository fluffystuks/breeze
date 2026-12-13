#!/usr/bin/env bash
set -euo pipefail

OS="$(uname -s)"
ARCH="$(uname -m)"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT
GITHUB_REPO="fluffystuks/mihomo-lite"

case "$OS:$ARCH" in
  Darwin:arm64|Darwin:aarch64) ASSET="mihomo-lite-darwin-arm64" ;;
  Darwin:x86_64)               ASSET="mihomo-lite-darwin-amd64" ;;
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
    echo "Устанавливаю последнюю версию mihomo с GitHub Releases..."
    case "$ARCH" in
      x86_64|amd64) ASSET_ARCH="linux-amd64-compatible" ;;
      aarch64|arm64) ASSET_ARCH="linux-arm64" ;;
    esac

    TAG="$(curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/MetaCubeX/mihomo/releases/latest | awk -F/ '{print $NF}')"
    if [ -z "$TAG" ]; then
      echo "Не удалось получить версию mihomo. Скачайте вручную: https://github.com/MetaCubeX/mihomo/releases"
      exit 1
    fi
    ASSET_NAME="mihomo-${ASSET_ARCH}-${TAG}.gz"
    DL_URL="https://github.com/MetaCubeX/mihomo/releases/download/${TAG}/${ASSET_NAME}"

    TMP_GZ="$(mktemp /tmp/mihomo.XXXXXX.gz)"
    curl -fsSL "$DL_URL" -o "$TMP_GZ"
    EXPECTED_SHA="$(curl -fsSL -H "User-Agent: mihomo-lite" "https://api.github.com/repos/MetaCubeX/mihomo/releases/tags/${TAG}" 2>/dev/null | awk -v asset="$ASSET_NAME" '
      index($0, "\"name\": \"" asset "\"") > 0 { found = 1; next }
      found && /"name"[[:space:]]*:/ { found = 0 }
      found && /"digest"[[:space:]]*:[[:space:]]*"sha256:[0-9a-fA-F]{64}"/ {
        sub(/^.*sha256:/, "")
        sub(/".*$/, "")
        print tolower($0)
        exit
      }
    ' || true)"
    if [ -n "$EXPECTED_SHA" ]; then
      ACTUAL_SHA=""
      if command -v sha256sum >/dev/null 2>&1; then
        ACTUAL_SHA="$(sha256sum "$TMP_GZ" | awk '{print tolower($1)}')"
      elif command -v shasum >/dev/null 2>&1; then
        ACTUAL_SHA="$(shasum -a 256 "$TMP_GZ" | awk '{print tolower($1)}')"
      fi
      if [ -n "$ACTUAL_SHA" ] && [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
        echo "Ошибка: не совпала контрольная сумма SHA-256 для $ASSET_NAME!"
        rm -f "$TMP_GZ"
        exit 1
      fi
    fi
    gzip -t "$TMP_GZ" || { echo "Ошибка: скачанный архив повреждён ($DL_URL)"; rm -f "$TMP_GZ"; exit 1; }
    gzip -d "$TMP_GZ"
    chmod +x "${TMP_GZ%.gz}"
    "${TMP_GZ%.gz}" -v >/dev/null 2>&1 || { echo "Ошибка: бинарник mihomo не запускается"; rm -f "${TMP_GZ%.gz}"; exit 1; }
    sudo install -m 755 "${TMP_GZ%.gz}" /usr/local/bin/mihomo
    rm -f "${TMP_GZ%.gz}"
    echo "Установлен: /usr/local/bin/mihomo ($TAG)"
  fi

  MIHOMO_BIN="$(command -v mihomo)"
  sudo mkdir -p "$MIHOMO_DIR"

  sudo tee /etc/systemd/system/mihomo.service >/dev/null <<EOF
[Unit]
Description=mihomo daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=$MIHOMO_BIN -d $MIHOMO_DIR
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
BASE="https://github.com/$GITHUB_REPO/releases/download/rust-build"
curl -fsSL --retry 2 "$BASE/$ASSET" -o "$TMP_VPN"
curl -fsSL --retry 2 "$BASE/SHA256SUMS.txt" -o "$TMP_DIR/sums"
EXPECTED_SHA="$(awk -v a="$ASSET" '$2 == a {print $1}' "$TMP_DIR/sums")"
check_sha() {
  local actual
  if command -v sha256sum >/dev/null; then
    actual="$(sha256sum "$1")"
  else
    actual="$(shasum -a 256 "$1")"
  fi
  [ "${actual%% *}" = "$2" ] || { echo "Ошибка SHA-256: $1" >&2; exit 1; }
}
check_sha "$TMP_VPN" "$EXPECTED_SHA"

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
    sudo mkdir -p "$MIHOMO_DIR"
    sudo chown "$(id -u)" "$MIHOMO_DIR"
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
echo "  vpn add <ссылка_на_подписку>"
echo "  vpn on"

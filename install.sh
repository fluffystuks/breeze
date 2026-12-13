#!/usr/bin/env bash
set -euo pipefail

OS="$(uname -s)"
ARCH="$(uname -m)"
REPO_DIR="$(cd "$(dirname "$0")" && pwd)"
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
  if [ -d "/opt/homebrew" ]; then
    MIHOMO_DIR="/opt/homebrew/etc/mihomo"
    BIN_DIR="/opt/homebrew/bin"
  else
    MIHOMO_DIR="/usr/local/etc/mihomo"
    BIN_DIR="/usr/local/bin"
  fi

  if ! command -v mihomo >/dev/null 2>&1; then
    echo "Устанавливаю mihomo через Homebrew..."
    brew install mihomo
  fi
  mkdir -p "$MIHOMO_DIR" "$BIN_DIR"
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
TMP_VPN="$(mktemp /tmp/mihomo-lite-vpn.XXXXXX)"
DL_URL="https://github.com/${GITHUB_REPO}/releases/latest/download/${ASSET}"
SUMS_URL="https://github.com/${GITHUB_REPO}/releases/latest/download/SHA256SUMS.txt"

if curl -fsSL "$DL_URL" -o "$TMP_VPN" 2>/dev/null; then
  if EXPECTED_SHA="$(curl -fsSL "$SUMS_URL" 2>/dev/null | awk -v a="$ASSET" '$2 == a {print tolower($1); exit}')" && [ -n "$EXPECTED_SHA" ]; then
    ACTUAL_SHA=""
    if command -v sha256sum >/dev/null 2>&1; then
      ACTUAL_SHA="$(sha256sum "$TMP_VPN" | awk '{print tolower($1)}')"
    elif command -v shasum >/dev/null 2>&1; then
      ACTUAL_SHA="$(shasum -a 256 "$TMP_VPN" | awk '{print tolower($1)}')"
    fi
    if [ -n "$ACTUAL_SHA" ] && [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
      echo "Ошибка: не совпала контрольная сумма SHA-256 для $ASSET!"
      rm -f "$TMP_VPN"
      exit 1
    fi
  fi
  chmod +x "$TMP_VPN"
elif [ -f "$REPO_DIR/Cargo.toml" ] && command -v cargo >/dev/null 2>&1; then
  echo "Релиз на GitHub не найден, собираю бинарник локально через cargo..."
  (cd "$REPO_DIR" && cargo build --release)
  cp "$REPO_DIR/target/release/vpn" "$TMP_VPN"
  chmod +x "$TMP_VPN"
else
  rm -f "$TMP_VPN"
  echo "Ошибка: не удалось скачать $DL_URL и не найден cargo для локальной сборки."
  exit 1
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

if ! grep -qF "vpn completions" "$SHELL_RC" 2>/dev/null; then
  printf '\n%s\n' "$COMP_LINE" >> "$SHELL_RC"
  echo "Добавлено автодополнение в $SHELL_RC"
fi

echo "Готово! Выполните:"
echo "  source $SHELL_RC"
echo "  vpn add <ссылка_на_подписку>"
echo "  vpn on"

#!/usr/bin/env bash
set -euo pipefail

OS="$(uname -s)"
REPO_DIR="$(cd "$(dirname "$0")" && pwd)"

if [ "$OS" = "Darwin" ]; then
  if [ -d "/opt/homebrew" ]; then
    MIHOMO_DIR="/opt/homebrew/etc/mihomo"
  else
    MIHOMO_DIR="/usr/local/etc/mihomo"
  fi

  if ! command -v mihomo >/dev/null 2>&1; then
    echo "Устанавливаю mihomo через Homebrew..."
    brew install mihomo
  fi

  mkdir -p "$MIHOMO_DIR"

elif [ "$OS" = "Linux" ]; then
  MIHOMO_DIR="/etc/mihomo"

  if ! command -v mihomo >/dev/null 2>&1; then
    echo "Устанавливаю последнюю версию mihomo с GitHub Releases..."
    ARCH="$(uname -m)"
    case "$ARCH" in
      x86_64|amd64) ASSET_ARCH="linux-amd64-compatible" ;;
      aarch64|arm64) ASSET_ARCH="linux-arm64" ;;
      *) echo "Неподдерживаемая архитектура: $ARCH"; exit 1 ;;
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
    else
      echo "Предупреждение: не удалось получить SHA-256 из GitHub API, пропускаю проверку хеша"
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
else
  echo "Для Windows используйте windows/install.ps1"
  exit 1
fi

case "${SHELL:-}" in
  */zsh) SHELL_RC="$HOME/.zshrc" ;;
  *) SHELL_RC="$HOME/.bashrc" ;;
esac

if ! grep -q "mihomo-lite/vpn.zsh" "$SHELL_RC" 2>/dev/null; then
  printf '\nsource "%s/vpn.zsh"\n' "$REPO_DIR" >> "$SHELL_RC"
  echo "Добавлен source в $SHELL_RC"
fi

echo "Готово! Выполните:"
echo "  source $SHELL_RC"
echo "  vpn add <ссылка_на_подписку>"
echo "  vpn on"

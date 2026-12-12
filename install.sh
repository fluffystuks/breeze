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
  cp "$REPO_DIR/update.py" "$MIHOMO_DIR/update.py"
  chmod +x "$MIHOMO_DIR/update.py"

elif [ "$OS" = "Linux" ]; then
  MIHOMO_DIR="/etc/mihomo"

  if ! command -v mihomo >/dev/null 2>&1; then
    echo "mihomo не найден. Установите бинарник mihomo в /usr/local/bin/mihomo:"
    echo "  https://github.com/MetaCubeX/mihomo/releases"
    exit 1
  fi

  MIHOMO_BIN="$(command -v mihomo)"
  sudo mkdir -p "$MIHOMO_DIR"
  sudo cp "$REPO_DIR/update.py" "$MIHOMO_DIR/update.py"
  sudo chmod +x "$MIHOMO_DIR/update.py"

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

SHELL_RC="$HOME/.zshrc"
if [ -n "${BASH_VERSION:-}" ] || [ ! -f "$HOME/.zshrc" ]; then
  SHELL_RC="$HOME/.bashrc"
fi

if ! grep -q "mihomo-lite/vpn.zsh" "$SHELL_RC" 2>/dev/null; then
  printf '\nsource "%s/vpn.zsh"\n' "$REPO_DIR" >> "$SHELL_RC"
  echo "Добавлен source в $SHELL_RC"
fi

echo "Готово! Выполните:"
echo "  source $SHELL_RC"
echo "  vpn add <ссылка_на_подписку>"
echo "  vpn on"

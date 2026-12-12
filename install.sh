#!/usr/bin/env bash
set -euo pipefail

MIHOMO_DIR="/opt/homebrew/etc/mihomo"
REPO_DIR="$(cd "$(dirname "$0")" && pwd)"

if ! command -v mihomo >/dev/null 2>&1; then
  echo "Устанавливаю mihomo через Homebrew..."
  brew install mihomo
fi

mkdir -p "$MIHOMO_DIR"
cp "$REPO_DIR/update.py" "$MIHOMO_DIR/update.py"
chmod +x "$MIHOMO_DIR/update.py"

if ! grep -q "mihomo-lite/vpn.zsh" "$HOME/.zshrc" 2>/dev/null; then
  printf '\nsource "%s/vpn.zsh"\n' "$REPO_DIR" >> "$HOME/.zshrc"
  echo "Добавлен source в ~/.zshrc"
fi

echo "Готово! Выполните:"
echo "  source ~/.zshrc"
echo "  vpn add <ссылка_на_подписку>"
echo "  vpn on"

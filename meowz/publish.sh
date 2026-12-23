#!/usr/bin/env bash
# Stable clients pin the archive hash. Never replace a package used by older clients.
set -euo pipefail
tag=meowz-packages
if ! gh release view "$tag" >/dev/null 2>&1; then
  gh release create "$tag" --target "$GITHUB_SHA" --prerelease --latest=false \
    --title 'MeowZ · пакеты для автообновления' \
    --notes 'Клиент скачивает нужный архив автоматически. Для установки используйте последний стабильный релиз.'
fi
work=$(mktemp -d)
for archive in dist/*.meowz.zip; do
  hash=$(sha256sum "$archive" | cut -d' ' -f1)
  file="$hash.zip"
  mv "$archive" "$work/$file"
  if ! gh release upload "$tag" "$work/$file"; then
    # Reuse an existing asset only after verifying its contents.
    gh release download "$tag" --pattern "$file" --dir "$work/existing"
    cmp "$work/$file" "$work/existing/$file"
  fi
done

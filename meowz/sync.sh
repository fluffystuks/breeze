#!/usr/bin/env bash
# Export tracked Rust sources only. Never copy local profiles or machine backups.
set -euo pipefail
cd "$(dirname "$0")"
repo=${1:-../../MeowZ}
base=$(cat revision)
git -C "$repo" merge-base --is-ancestor "$base" HEAD
git -C "$repo" diff --check "$base" -- 'crates/**/*.rs'
tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
git -C "$repo" diff --no-ext-diff --no-color --full-index "$base" -- 'crates/**/*.rs' > "$tmp"
test -s "$tmp"
cp "$tmp" desktop.patch

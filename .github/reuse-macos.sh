#!/usr/bin/env bash
# Only promote a successful push from this repository's release workflow.
set -euo pipefail
repo="repos/$GITHUB_REPOSITORY"
tree=$(git rev-parse 'HEAD^{tree}')
asset=mihomo-lite-darwin-arm64
runs=$(gh api "$repo/actions/workflows/release.yml/runs?branch=develop&event=push&status=success&per_page=10" \
  --jq '.workflow_runs[] | select(.head_repository.id == .repository.id) | [.id,.head_sha] | @tsv')
while read -r run commit; do
  [[ -n "$run" ]] || continue
  source_tree=$(gh api "$repo/git/commits/$commit" --jq .tree.sha)
  [[ "$source_tree" == "$tree" ]] || continue
  gh run download "$run" --name macos-stable-candidate --dir dist
  python3 breeze-core/package.py --verify "$asset"
  grep -aqF meowz-packages "dist/$asset"
  echo "Reusing macOS from develop run $run ($commit, tree $tree)"
  echo "found=true" >> "$GITHUB_OUTPUT"
  exit 0
done <<< "$runs"

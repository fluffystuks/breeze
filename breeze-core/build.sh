#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../kernel-src"
git apply --index --whitespace=error ../breeze-core/desktop.patch
if [[ "$MEOWZ_TARGET" == *-windows-* ]]; then
  git apply --index --whitespace=error ../breeze-core/windows-dns.patch
  cp ../breeze-core/windows-dns.ps1 crates/meowz-listener/src/tun/
fi
if [[ "$MEOWZ_TARGET" == aarch64-pc-windows-msvc ]]; then
  # BoringSSL's assembly sources fail to link with the ARM64 VS generator.
  toolchain="$(mktemp)"
  trap 'rm -f "$toolchain"' EXIT
  cat > "$toolchain" <<'CMAKE'
set(OPENSSL_NO_ASM YES CACHE BOOL "Disable BoringSSL assembly")
set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreadedDLL CACHE STRING "Use the release CRT")
CMAKE
  export CMAKE_TOOLCHAIN_FILE="$(cygpath -m "$toolchain")"
fi
cargo +stable build --release --locked --target "$MEOWZ_TARGET" --bin meowz
if [[ "$RUNNER_OS" == Windows ]]; then
  "$BASH" scripts/fetch-wintun.sh --target "$MEOWZ_TARGET" --outdir wintun
fi

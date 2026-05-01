#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUST_TOOLCHAIN="${RUST_TOOLCHAIN:-stable}"
SKIP_TESTS="${SKIP_TESTS:-0}"
SKIP_INSTALL="${SKIP_INSTALL:-0}"
SKIP_DESKTOP="${SKIP_DESKTOP:-0}"

cd "$ROOT"

step() {
  printf '\n==> %s\n' "$1"
}

if [ "$SKIP_INSTALL" != "1" ]; then
  step "Install desktop UI dependencies"
  npm ci --prefix apps/desktop-ui
fi

step "Build desktop UI"
npm run build --prefix apps/desktop-ui

if [ "$SKIP_TESTS" != "1" ]; then
  step "Run Rust tests"
  cargo "+${RUST_TOOLCHAIN}" test --workspace
fi

step "Check desktop crate"
cargo "+${RUST_TOOLCHAIN}" check -p opend-desktop

step "Build CLI release binary"
cargo "+${RUST_TOOLCHAIN}" build -p opend-cli --release

if [ "$SKIP_DESKTOP" != "1" ]; then
  step "Build desktop bundle"
  (
    cd crates/opend-desktop
    "$ROOT/apps/desktop-ui/node_modules/.bin/tauri" build
  )
fi

step "Release artifacts"
mapfile -t artifacts < <(find target/release -maxdepth 3 -type f \( \
  -name 'opend' -o \
  -name 'opend.exe' -o \
  -name '*.msi' -o \
  -name '*.dmg' -o \
  -name '*.AppImage' -o \
  -name '*.deb' -o \
  -name '*.rpm' \
\) -print)
printf '%s\n' "${artifacts[@]}"

if [ "${#artifacts[@]}" -gt 0 ]; then
  checksum_path="target/release/checksums-unix.txt"
  : > "$checksum_path"
  for artifact in "${artifacts[@]}"; do
    if command -v sha256sum >/dev/null 2>&1; then
      sha256sum "$artifact" >> "$checksum_path"
    else
      shasum -a 256 "$artifact" >> "$checksum_path"
    fi
  done
  step "Checksums"
  cat "$checksum_path"
fi

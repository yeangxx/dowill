#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUST_TOOLCHAIN="${RUST_TOOLCHAIN:-stable}"
SKIP_TESTS="${SKIP_TESTS:-0}"
SKIP_DESKTOP="${SKIP_DESKTOP:-0}"

cd "$ROOT"

step() {
  printf '\n==> %s\n' "$1"
}

step "Install desktop UI dependencies"
npm install --prefix apps/desktop-ui

step "Build desktop UI"
npm run build --prefix apps/desktop-ui

if [ "$SKIP_TESTS" != "1" ]; then
  step "Run Rust tests"
  cargo "+${RUST_TOOLCHAIN}" test --workspace
fi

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
find target/release -maxdepth 2 -type f \( \
  -name 'opend' -o \
  -name 'opend.exe' -o \
  -name '*.msi' -o \
  -name '*.dmg' -o \
  -name '*.AppImage' -o \
  -name '*.deb' -o \
  -name '*.rpm' \
\) -print

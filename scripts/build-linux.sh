#!/usr/bin/env bash
# Build CAT-Rust for Linux (Ubuntu 22.04/24.04, Debian 12+).
# Produces: engine binaries + Tauri app + optional .deb package.
#
#   ./build-linux.sh            # build everything + .deb
#   ./build-linux.sh --no-deb   # binaries only
#   ./build-linux.sh --test     # run the test suite too
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$SCRIPT_DIR")"          # D:\cat-rust equivalent on Linux
ENGINE="$ROOT/engine"
APP="$ROOT/app"

DEB=1; RUN_TESTS=0
for arg in "$@"; do
  case "$arg" in
    --no-deb) DEB=0 ;;
    --test) RUN_TESTS=1 ;;
  esac
done

echo "==> [1/5] System dependencies (sudo may ask for a password)"
NEED_GTK=0
if [ ! -d "$APP/src-tauri" ] || [ "${SKIP_APP:-0}" != "1" ]; then NEED_GTK=1; fi
PKGS=(build-essential pkg-config libsqlite3-dev curl git)
if [ "$NEED_GTK" = 1 ]; then
  PKGS+=(libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libudev-dev libxdo-dev file)
fi
sudo apt-get update -qq
sudo apt-get install -y -qq "${PKGS[@]}"

echo "==> [2/5] Rust toolchain"
if ! command -v cargo >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
  source "$HOME/.cargo/env"
fi
rustup show active-toolchain || rustup toolchain install stable

echo "==> [3/5] Engine (pure Rust; bundled SQLite, no system libs needed)"
cd "$ENGINE"
cargo build --release
if [ "$RUN_TESTS" = 1 ]; then cargo test --release; fi
cattool="$ENGINE/target/release/cattool"
echo "    cattool: $cattool ($("$cattool" --help 2>&1 | head -1))"

echo "==> [4/5] Tauri app (WebKitGTK shell)"
if [ -d "$APP/src-tauri" ] && [ "$NEED_GTK" = 1 ]; then
  (cd "$APP/src-tauri" && cargo build --release)
  app_bin="$APP/src-tauri/target/release/cat-app"
  echo "    cat-app: $app_bin"
else
  app_bin=""
fi

echo "==> [5/5] Packaging"
BIN="$ROOT/dist/linux-x86_64"
mkdir -p "$BIN"
cp "$cattool" "$BIN/"
if [ -n "$app_bin" ]; then cp "$app_bin" "$BIN/"; fi
cp "$ROOT/docs/manual.html" "$BIN/" 2>/dev/null || true

if [ "$DEB" = 1 ]; then
  VERSION="0.1.0"
  PKGDIR="$ROOT/dist/deb/cat-rust-$VERSION"
  rm -rf "$ROOT/dist/deb"
  mkdir -p "$PKGDIR/DEBIAN" \
           "$PKGDIR/opt/cat-rust/bin" \
           "$PKGDIR/usr/share/applications" \
           "$PKGDIR/usr/share/doc/cat-rust" \
           "$PKGDIR/usr/share/icons/hicolor/apps/64x64"
  install -m755 "$cattool" "$PKGDIR/opt/cat-rust/bin/cattool"
  [ -n "$app_bin" ] && install -m755 "$app_bin" "$PKGDIR/opt/cat-rust/bin/cat-app"
  [ -f "$ROOT/docs/manual.html" ] && install -m644 "$ROOT/docs/manual.html" "$PKGDIR/usr/share/doc/cat-rust/"

  # desktop entry
  cat > "$PKGDIR/usr/share/applications/cat-rust.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Grumpy CAT
GenericName=Computer-Aided Translation Tool
Comment=Fast TM-based CAT alternative
Exec=/opt/cat-rust/bin/cat-app
Terminal=false
Categories=Office;Translation;
EOF

  cat > "$PKGDIR/DEBIAN/control" <<EOF
Package: grumpy-cat
Version: $VERSION
Section: office
Priority: optional
Architecture: amd64
Depends: libwebkit2gtk-4.1-0, libgtk-3-0
Maintainer: CAT-Rust project <noreply@localhost>
Description: Fast and lightweight CAT (computer-aided translation) tool
 Rust engine: SQLite TM with dictionary fuzzy index, TMX/SDLXLIFF/PO/MD/DOCX/
 TBX support, QA checks, OpenAI-compatible MT. Per-user, no admin rights.
EOF

  # symlink cattool into PATH
  mkdir -p "$PKGDIR/usr/local/bin"
  ln -sf /opt/cat-rust/bin/cattool "$PKGDIR/usr/local/bin/cattool"

  dpkg-deb --build --root-owner-group "$PKGDIR" "$ROOT/dist/grumpy-cat_${VERSION}_amd64.deb"
  echo "    .deb: $ROOT/dist/grumpy-cat_${VERSION}_amd64.deb"
  echo "    install:  sudo apt install ./dist/grumpy-cat_${VERSION}_amd64.deb"
  echo "    remove:   sudo apt remove cat-rust"
fi

echo "==> Done. Binaries in $BIN"

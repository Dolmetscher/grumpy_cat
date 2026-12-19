#!/usr/bin/env bash
# Build Grumpy CAT for macOS (Apple Silicon aarch64 + Intel x86_64).
# Produces: cattool CLI + Grumpy CAT.app bundle (+ optional universal binary).
#
#   ./build-macos.sh              # native arch, .app bundle
#   ./build-macos.sh --universal  # arm64 + x86_64 combined
#   ./build-macos.sh --test       # run test suite
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$SCRIPT_DIR")"
ENGINE="$ROOT/engine"
APP="$ROOT/app"

UNIVERSAL=0; RUN_TESTS=0
for arg in "$@"; do
  case "$arg" in
    --universal) UNIVERSAL=1 ;;
    --test) RUN_TESTS=1 ;;
  esac
done

echo "==> [1/5] System dependencies"
if ! command -v brew >/dev/null 2>&1; then
  echo "    Homebrew not found — install from https://brew.sh first"; exit 1
fi
brew list pkg-config >/dev/null 2>&1 || brew install pkg-config
# WebKitGTK needed for Tauri on macOS (WKWebView used via wry: no extra frameworks,
# but build tooling needs some system bits — they ship with Xcode CLT).
xcode-select -p >/dev/null 2>&1 || { echo "    Run: xcode-select --install"; exit 1; }

echo "==> [2/5] Rust toolchain"
if ! command -v cargo >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
  source "$HOME/.cargo/env"
fi
if [ "$UNIVERSAL" = 1 ]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
fi

echo "==> [3/5] Engine"
cd "$ENGINE"
if [ "$UNIVERSAL" = 1 ]; then
  cargo build --release --target aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  mkdir -p target/release
  lipo -create \
    target/aarch64-apple-darwin/release/cattool \
    target/x86_64-apple-darwin/release/cattool \
    -output target/release/cattool
else
  cargo build --release
fi
if [ "$RUN_TESTS" = 1 ]; then cargo test --release; fi
cattool="$ENGINE/target/release/cattool"

echo "==> [4/5] Tauri app"
app_bin="$ENGINE/target/release/cat-app"   # default staging path
if [ -d "$APP/src-tauri" ]; then
  if [ "$UNIVERSAL" = 1 ]; then
    (cd "$APP/src-tauri" \
      && cargo build --release --target aarch64-apple-darwin \
      && cargo build --release --target x86_64-apple-darwin)
    mkdir -p "$APP/src-tauri/target/release"
    lipo -create \
      "$APP/src-tauri/target/aarch64-apple-darwin/release/cat-app" \
      "$APP/src-tauri/target/x86_64-apple-darwin/release/cat-app" \
      -output "$APP/src-tauri/target/release/cat-app"
  else
    (cd "$APP/src-tauri" && cargo build --release)
  fi
  app_bin="$APP/src-tauri/target/release/cat-app"
fi

echo "==> [5/5] .app bundle"
APPNAME="Grumpy CAT"
BUNDLE="$ROOT/dist/macos/$APPNAME.app"
rm -rf "$BUNDLE"
mkdir -p "$BUNDLE/Contents/MacOS" "$BUNDLE/Contents/Resources"
cp "$app_bin" "$BUNDLE/Contents/MacOS/cat-app"
cp "$cattool" "$BUNDLE/Contents/MacOS/cattool"
[ -f "$ROOT/docs/manual.html" ] && cp "$ROOT/docs/manual.html" "$BUNDLE/Contents/Resources/"

# icon: build .icns from icon.png via iconset (native macOS tool)
ICON_SRC="$ROOT/app/src-tauri/icons/icon.png"
if [ -f "$ICON_SRC" ]; then
  ISET="$BUNDLE.iconset"
  rm -rf "$ISET" && mkdir -p "$ISET"
  sips -z 16 16     "$ICON_SRC" --out "$ISET/icon_16x16.png"      >/dev/null
  sips -z 32 32     "$ICON_SRC" --out "$ISET/icon_16x16@2x.png"   >/dev/null
  sips -z 32 32     "$ICON_SRC" --out "$ISET/icon_32x32.png"      >/dev/null
  sips -z 64 64     "$ICON_SRC" --out "$ISET/icon_32x32@2x.png"   >/dev/null
  sips -z 128 128   "$ICON_SRC" --out "$ISET/icon_128x128.png"    >/dev/null
  sips -z 256 256   "$ICON_SRC" --out "$ISET/icon_128x128@2x.png" >/dev/null
  sips -z 256 256   "$ICON_SRC" --out "$ISET/icon_256x256.png"    >/dev/null
  sips -z 512 512   "$ICON_SRC" --out "$ISET/icon_256x256@2x.png" >/dev/null
  sips -z 512 512   "$ICON_SRC" --out "$ISET/icon_512x512.png"    >/dev/null
  sips -z 1024 1024 "$ICON_SRC" --out "$ISET/icon_512x512@2x.png" >/dev/null
  iconutil -c icns "$ISET" -o "$BUNDLE/Contents/Resources/grumpycat.icns" && rm -rf "$ISET"
  cp "$ICON_SRC" "$BUNDLE/Contents/Resources/icon.png"
fi

cat > "$BUNDLE/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APPNAME</string>
  <key>CFBundleDisplayName</key><string>Grumpy CAT</string>
  <key>CFBundleIdentifier</key><string>app.grumpycat.desktop</string>
  <key>CFBundleVersion</key><string>0.1.0</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleExecutable</key><string>cat-app</string>
  <key>CFBundleIconFile</key><string>grumpycat</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>10.15</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

# ad-hoc signature so Gatekeeper does not hard-block local runs
codesign --force --deep --sign - "$BUNDLE" 2>/dev/null || echo "    (codesign skipped)"

mkdir -p "$ROOT/dist/macos"
echo "==> Done."
echo "    .app: $BUNDLE"
echo "    cattool also at: $cattool"
echo "    First launch of unsigned builds: right-click -> Open (or: xattr -cr '$BUNDLE')"

#!/bin/bash
# teravoice.app を組み立てる（dist/teravoice.app）。GitHub Actions で使う。
# 手元での署名し直しと入れ替えは scripts/install.sh。
# 出自: terahid の scripts/bundle.sh
set -euo pipefail
cd "$(dirname "$0")/.."

NAME=teravoice
VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
APP=dist/$NAME.app

cargo build --release --locked -p teravoice-app
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps --locked | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET_DIR/release/$NAME" "$APP/Contents/MacOS/$NAME"
scripts/fetch_speech.sh "$APP/Contents/MacOS/speech"
swiftc -O -parse-as-library -target arm64-apple-macos26.0 -o "$APP/Contents/MacOS/teravoice-apple" crates/teravoice-engines/apple/teravoice-apple.swift
strip "$APP/Contents/MacOS/teravoice-apple"
cp THIRD_PARTY_NOTICES.md LICENSE-MIT LICENSE-APACHE "$APP/Contents/Resources/"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>com.ikotera.teravoice</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>teravoice listens only while you hold the shortcut, and turns your speech into text.</string>
</dict>
</plist>
PLIST

codesign --force --sign - "$APP/Contents/MacOS/speech" "$APP/Contents/MacOS/teravoice-apple"
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"
echo "==> 作成: ${APP} ${VERSION}（$(du -sh "$APP" | cut -f1)）"

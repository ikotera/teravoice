#!/bin/bash
# speech.cpp（MIT）の実行ファイルを取得し、SHA-256 を照合して $1 に置く。
# 版を上げるときは、リリースの SHA256SUMS の macos-arm64-metal の値に書き換える。
set -euo pipefail

VERSION=0.20.3
SHA256=5e572f8b8fa0c000ada1bebea43a8afb4155fc99d570368375d26d4fe4d8ed22
NAME=speech-$VERSION-macos-arm64-metal.zip

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL --retry 3 -o "$work/$NAME" "https://github.com/nyosegawa/speech.cpp/releases/download/v$VERSION/$NAME"
echo "$SHA256  $work/$NAME" | shasum -a 256 -c - >/dev/null
unzip -q "$work/$NAME" speech -d "$work"
install -m 755 "$work/speech" "$1"
echo "==> speech.cpp $VERSION を取得"

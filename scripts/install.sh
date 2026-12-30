#!/bin/bash
# GitHub Actions で作った teravoice.app を取得し、手元の証明書で署名し直して /Applications に置く。
#
#   scripts/install.sh [<run-id>]   # 省略すると、いまのコミットの成功した実行
#
# 証明書で署名すると、マイク・アクセシビリティの許可が版をまたいで保たれる。古い版は ~/Backups に移す。
set -euo pipefail
cd "$(dirname "$0")/.."

REPO=ikotera/teravoice
APP=/Applications/teravoice.app
sha=$(git rev-parse HEAD)
run=${1:-$(gh run list -R $REPO --commit "$sha" --status success --json databaseId --jq '.[0].databaseId')}
[[ -n "$run" ]] || { echo "$sha の成功した実行が無い" >&2; exit 1; }
identity=$(security find-identity -v -p codesigning | awk '/Apple Development/{print $2; exit}')
[[ -n "$identity" ]] || { echo "Apple Development の証明書が無い（許可が版ごとに外れるため中止）" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
gh run download "$run" -R $REPO -D "$work"
ditto -x -k "$work"/*/teravoice.app.zip "$work/app"
new=$work/app/teravoice.app
xattr -dr com.apple.quarantine "$new" 2>/dev/null || true
codesign --force --sign "$identity" "$new/Contents/MacOS/speech" "$new/Contents/MacOS/teravoice-apple"
codesign --force --sign "$identity" "$new"
codesign --verify --deep --strict "$new"

pkill -x teravoice 2>/dev/null && sleep 1 || true
if [[ -d $APP ]]; then
  mkdir -p ~/Backups
  mv "$APP" ~/Backups/"teravoice-$(date +%Y%m%d-%H%M%S).app"
fi
ditto "$new" "$APP"
codesign --verify --deep --strict "$APP"
cmp "$new/Contents/MacOS/teravoice" "$APP/Contents/MacOS/teravoice"
echo "==> $APP $(defaults read $APP/Contents/Info.plist CFBundleShortVersionString)（run ${run}）"

#!/bin/bash
# 打一个签好名、公证过的 Mac 安装包（DMG）。
#
#   scripts/release-mac.sh
#
# 用到：
#   - 钥匙串里的「Developer ID Application: KWUN KUI YANG (KH92R9C2Q5)」证书
#   - App Store Connect API 密钥（~/.appstoreconnect/asc.env 里写着它的 ID 和 .p8 文件在哪），公证用
#   - 自动更新的签名私钥 .secrets/updater.key（没有密码；不进代码库，另有备份）
# 产物：
#   target/release/bundle/dmg/While Reader_<版本>_aarch64.dmg          给新用户下载
#   target/release/updater-out/While-Reader_<版本>_aarch64.app.tar.gz   给老用户自动更新的包
#   target/release/updater-out/latest.json                              自动更新查的那份说明（更新说明取自 RELEASE_NOTES.txt，必须先写好）
# 脚本不上传任何东西，最后会打出要传哪几个文件到哪里。
set -euo pipefail

cd "$(dirname "$0")/.."
source ~/.cargo/env 2>/dev/null || true
# shellcheck disable=SC1090
source ~/.appstoreconnect/asc.env

IDENTITY="Developer ID Application: KWUN KUI YANG (KH92R9C2Q5)"
export APPLE_SIGNING_IDENTITY="$IDENTITY"
# Tauri 打包时用这三个变量把 .app 送去公证并钉上公证票据
export APPLE_API_ISSUER="$ASC_ISSUER_ID"
export APPLE_API_KEY="$ASC_KEY_ID"
export APPLE_API_KEY_PATH="$ASC_KEY_PATH"
# 和 tauri.conf.json 里的 minimumSystemVersion 一致（两个小助手也按这个编译）
export MACOSX_DEPLOYMENT_TARGET=11.0

# 自动更新：给 .app 再打一个 .app.tar.gz 并签名。只在发版时开（平时的 tauri build、自己用的 google-tts 版本不需要密钥）
# 英文界面的用户看英文说明：RELEASE_NOTES.en.txt（必须有）
if [ ! -s RELEASE_NOTES.en.txt ]; then
  echo "没有英文更新说明：先写 RELEASE_NOTES.en.txt（给英文界面的用户看）" >&2
  exit 1
fi
if [ ! -s RELEASE_NOTES.txt ]; then
  echo "没有更新说明：先写 RELEASE_NOTES.txt（给用户看的中文，几句话说清这一版有什么新东西）" >&2
  exit 1
fi
UPDATER_KEY=".secrets/updater.key"
if [ ! -f "$UPDATER_KEY" ]; then
  echo "没有自动更新的签名私钥：$UPDATER_KEY（从备份里拷回来）" >&2
  exit 1
fi
TAURI_SIGNING_PRIVATE_KEY="$(cat "$UPDATER_KEY")"
export TAURI_SIGNING_PRIVATE_KEY
# 密钥没设密码：显式给空，免得构建时停下来问
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""

# 不带 google-tts：Google 翻译的朗读接口不是正式对外的服务，不能放进给别人用的版本
npx tauri build --bundles app,dmg --config '{"bundle":{"createUpdaterArtifacts":true}}'

VERSION=$(node -p "require('./src-tauri/tauri.conf.json').version")
DMG="target/release/bundle/dmg/While Reader_${VERSION}_aarch64.dmg"
APP="target/release/bundle/macos/While Reader.app"

# .app 已经由 Tauri 签名、公证、钉好票据；DMG 本身也签名、公证，下载下来双击不会被拦
codesign --force --sign "$IDENTITY" --timestamp "$DMG"
xcrun notarytool submit "$DMG" --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" --wait
xcrun stapler staple "$DMG"

echo "── 检查 ──"
if grep -q -a "translate.google" "$APP/Contents/MacOS/While Reader"; then
  echo "发布版里不该有 Google 翻译的朗读接口" >&2
  exit 1
fi
codesign --verify --deep --strict --verbose=1 "$APP"
spctl --assess --type execute --verbose "$APP"
spctl --assess --type open --context context:primary-signature --verbose "$DMG"
xcrun stapler validate "$DMG"
ls -l "$DMG"

# ── 自动更新的包和 latest.json ──
UPDATER_OUT="target/release/updater-out"
TARBALL_SRC="target/release/bundle/macos/While Reader.app.tar.gz"
TARBALL_NAME="While-Reader_${VERSION}_aarch64.app.tar.gz"
if [ ! -f "$TARBALL_SRC" ] || [ ! -f "$TARBALL_SRC.sig" ]; then
  echo "没生成自动更新的包（$TARBALL_SRC 和它的 .sig）" >&2
  exit 1
fi
rm -rf "$UPDATER_OUT"
mkdir -p "$UPDATER_OUT"
# 文件名里不留空格（签名签的是内容，不是名字）
cp "$TARBALL_SRC" "$UPDATER_OUT/$TARBALL_NAME"

# 检查：包里解出来的 .app 签名、公证票据都要是好的，不然老用户更新完会被系统拦
CHECK_DIR="$(mktemp -d)"
tar -xzf "$UPDATER_OUT/$TARBALL_NAME" -C "$CHECK_DIR"
codesign --verify --deep --strict --verbose=1 "$CHECK_DIR/While Reader.app"
xcrun stapler validate "$CHECK_DIR/While Reader.app"
rm -rf "$CHECK_DIR"

# latest.json（Tauri 2 的静态格式）。更新说明取 RELEASE_NOTES.txt（用户在更新框里看到的，写给用户看的中文）
NOTES="$(cat RELEASE_NOTES.txt)"
NOTES_EN="$(cat RELEASE_NOTES.en.txt)"
BASE_URL="https://lettherebe.io/while-reader/download"
VERSION="$VERSION" NOTES="$NOTES" NOTES_EN="$NOTES_EN" URL="$BASE_URL/$TARBALL_NAME" SIG_FILE="$TARBALL_SRC.sig" OUT="$UPDATER_OUT/latest.json" node -e '
const fs = require("fs");
const e = process.env;
const entry = { signature: fs.readFileSync(e.SIG_FILE, "utf8").trim(), url: e.URL };
const latest = {
  version: e.VERSION,
  notes: e.NOTES,
  notes_en: e.NOTES_EN,
  pub_date: new Date().toISOString(),
  platforms: { "darwin-aarch64": entry },
};
fs.writeFileSync(e.OUT, JSON.stringify(latest, null, 2) + "\n");
'
echo
echo "── 要上传的（脚本不会自己传） ──"
echo "1. $UPDATER_OUT/$TARBALL_NAME  →  https://lettherebe.io/while-reader/download/$TARBALL_NAME"
echo "2. $DMG  →  给新用户下载的地方（网站上的 While Reader 下载页）"
echo "3. $UPDATER_OUT/latest.json  →  https://lettherebe.io/while-reader/latest.json"
echo "先传 1，确认能下载了，最后再传 3：latest.json 一换上去，老用户就会看到更新提示。"

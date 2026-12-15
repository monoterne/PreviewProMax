#!/usr/bin/env bash
# Build and verify the exact app ZIP distributed through Homebrew.
set -euo pipefail
release=$1
version=$2
icon=$3
[[ "$icon" == adaptive || "$icon" == legacy ]] || { echo "Use adaptive or legacy" >&2; exit 1; }
bundle="$release/bundle/mac-$icon"
app="$bundle/Preview Pro Max.app"
zip="$bundle/PreviewProMax-mac-$icon.app.zip"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$release/preview-pro-max" "$app/Contents/MacOS/"
cp LICENSE NOTICE LICENSE-APACHE LICENSE-BSD "$release/THIRD-PARTY.txt.gz" "$app/Contents/Resources/"
plist="$app/Contents/Info.plist"
cp packaging/Info.plist "$plist"
plutil -insert CFBundleVersion -string "$version" "$plist"
plutil -insert CFBundleShortVersionString -string "$version" "$plist"
if [[ "$icon" == adaptive ]]; then
  plutil -remove CFBundleIconFile "$plist"
  plutil -insert CFBundleIconName -string PreviewProMax "$plist"
  cp packaging/icons/Assets.car "$app/Contents/Resources/"
else
  cp packaging/icons/icon.icns "$app/Contents/Resources/"
fi
codesign --force --sign - --timestamp=none "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
unpacked=$(mktemp -d)
trap 'rm -rf "$unpacked"' EXIT
ditto -x -k "$zip" "$unpacked"
app="$unpacked/Preview Pro Max.app"
binary="$app/Contents/MacOS/preview-pro-max"
plist="$app/Contents/Info.plist"
codesign --verify --deep --strict "$app"
test -x "$binary"
test "$(lipo -archs "$binary")" = arm64
test "$(xcrun vtool -show-build "$binary" | awk '$1 == "minos" {print $2}')" = 15.0
test "$(plutil -extract LSMinimumSystemVersion raw "$plist")" = 15.0
test "$(plutil -extract CFBundleIdentifier raw "$plist")" = com.previewpromax.viewer
test "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version"
test "$(plutil -extract CFBundleDocumentTypes.0.LSItemContentTypes.0 raw "$plist")" = com.adobe.pdf
if [[ "$icon" == adaptive ]]; then
  test ! -e "$app/Contents/Resources/icon.icns"
  cmp packaging/icons/Assets.car "$app/Contents/Resources/Assets.car"
  test "$(plutil -extract CFBundleIconName raw "$plist")" = PreviewProMax
else
  cmp packaging/icons/icon.icns "$app/Contents/Resources/icon.icns"
  test ! -e "$app/Contents/Resources/Assets.car"
fi
stat -f '%N %z bytes' "$binary" "$zip"
find "$app" -type f -exec stat -f '%z' {} + | awk '{n+=$1} END{print "App", n, "bytes"}'
otool -L "$binary" | awk '
  NR > 1 && $1 !~ "^(/System/Library|/usr/lib)/" { print "Unexpected library", $1; bad=1 }
  END { exit bad+0 }
'

#!/usr/bin/env bash
# share bundle metadata, icons and signing between cargo run and releases
set -euo pipefail
release=$1
version=$2
variant=${3:-}
icon=$variant
if [[ -z "$variant" || "$variant" == --dev ]]; then
  os=$(sw_vers -productVersion)
  if (( ${os%%.*} >= 26 )); then icon=adaptive; else icon=legacy; fi
fi
[[ "$icon" == adaptive || "$icon" == legacy ]] || { echo "Use adaptive or legacy" >&2; exit 1; }
if [[ "$icon" == adaptive ]] && ! bash packaging/compile-icon.sh "$variant"; then
  if [[ "$variant" != --dev ]] || xcrun --find actool >/dev/null 2>&1; then
    exit 1
  fi
  echo "Using the flat icon for this development build." >&2
  icon=legacy
fi
bundle="$release/bundle/mac-$icon"
if [[ "$variant" == --dev ]]; then bundle="$release/bundle/mac-dev"; fi
app="$bundle/Preview Pro Max.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$release/preview-pro-max" "$app/Contents/MacOS/"
if [[ "$variant" != --dev ]]; then
  cp LICENSE NOTICE LICENSE-APACHE LICENSE-BSD "$release/THIRD-PARTY.txt.gz" "$app/Contents/Resources/"
fi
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
if [[ "$variant" == --dev ]]; then exit 0; fi

# verify the homebrew release zip
package="$bundle/PreviewProMax-mac-$icon"
zip="$package.app.zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
unpacked="$temp/installer"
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
test "$(plutil -extract CFBundleDisplayName raw "$plist")" = "Preview Pro Max"
test "$(plutil -extract CFBundleName raw "$plist")" = "Preview Pro Max"
test "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version"
test "$(plutil -extract CFBundleDocumentTypes.0.CFBundleTypeRole raw "$plist")" = Viewer
test "$(plutil -extract CFBundleDocumentTypes.0.LSHandlerRank raw "$plist")" = Default
test "$(plutil -extract CFBundleDocumentTypes.0.LSItemContentTypes.0 raw "$plist")" = com.adobe.pdf
if [[ "$icon" == adaptive ]]; then
  test ! -e "$app/Contents/Resources/icon.icns"
  cmp packaging/icons/Assets.car "$app/Contents/Resources/Assets.car"
  test "$(plutil -extract CFBundleIconName raw "$plist")" = PreviewProMax
else
  cmp packaging/icons/icon.icns "$app/Contents/Resources/icon.icns"
  test ! -e "$app/Contents/Resources/Assets.car"
fi
find "$app" -type f -exec stat -f '%z' {} + | awk '{n+=$1} END{print "App", n, "bytes"}'
otool -L "$binary" | awk '
  NR > 1 && $1 !~ "^(/System/Library|/usr/lib)/" { print "Unexpected library", $1; bad=1 }
  END { exit bad+0 }
'

# reuse the verified app for drag and drop installation
ln -s /Applications "$unpacked/Applications"
hdiutil create -ov -format UDZO -fs HFS+ -volname "Preview Pro Max" \
  -srcfolder "$unpacked" "$package.dmg"
stat -f '%N %z bytes' "$binary" "$zip" "$package.dmg"

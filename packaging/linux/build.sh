#!/usr/bin/env bash
# Stage one file tree for the deb, rpm and Flatpak export.
set -euo pipefail
release=$1
version=$2
case "$(uname -m)" in
  x86_64) deb_arch=amd64 ;;
  aarch64) deb_arch=arm64 ;;
  *) echo "Unsupported CPU" >&2; exit 1 ;;
esac
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
bundle="$release/bundle"
mkdir -p "$bundle/deb" "$bundle/rpm"
binary="$stage/usr/bin/preview-pro-max"
install -Dm755 "$release/preview-pro-max" "$binary"
install -Dm644 packaging/linux/preview-pro-max.desktop "$stage/usr/share/applications/preview-pro-max.desktop"
# Preserve existing launcher pins without duplicating the app in desktop menus.
legacy="$stage/usr/share/applications/Preview Pro Max.desktop"
cp packaging/linux/preview-pro-max.desktop "$legacy"
echo "NoDisplay=true" >> "$legacy"
for size in 32 128 256; do
  file="${size}x$size.png"
  if [[ "$size" = 256 ]]; then file=128x128@2x.png; fi
  install -Dm644 "packaging/icons/$file" "$stage/usr/share/icons/hicolor/${size}x$size/apps/preview-pro-max.png"
done
install -Dm644 LICENSE NOTICE LICENSE-APACHE LICENSE-BSD "$release/THIRD-PARTY.txt.gz" -t "$stage/usr/share/doc/preview-pro-max"

# dpkg-shlibdeps covers linked libraries. Wayland and wgpu also use dlopen.
mkdir "$stage/DEBIAN" "$stage/debian"
cat > "$stage/debian/control" <<CONTROL
Source: preview-pro-max

Package: preview-pro-max
Architecture: any
CONTROL
deps=$(cd "$stage" && dpkg-shlibdeps -O "$binary")
cat > "$stage/DEBIAN/control" <<CONTROL
Package: preview-pro-max
Version: $version
Architecture: $deb_arch
Maintainer: monoterne <monoterne@users.noreply.github.com>
Section: text
Priority: optional
Installed-Size: $(du -sk "$stage/usr" | cut -f1)
Depends: ${deps#shlibs:Depends=}, libwayland-client0, libxcb1, libvulkan1 | libegl1, xdg-utils
Recommends: xdg-desktop-portal, mesa-vulkan-drivers
Description: Preview Pro Max PDF viewer
 Read, search and annotate PDFs.
CONTROL
rm -r "$stage/debian"
deb="$bundle/deb/Preview_Pro_Max_${version}_${deb_arch}.deb"
dpkg-deb --build --root-owner-group -Zxz -z9 "$stage" "$deb"
test "$(dpkg-deb -f "$deb" Architecture)" = "$deb_arch"

rpmbuild -bb packaging/linux/preview-pro-max.spec \
  --define "_topdir $stage/rpm" --define "_rpmdir $bundle/rpm" \
  --define "_rpmfilename %{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}.rpm" \
  --define "app_version $version" --define "app_files $stage/usr"
rpm_file="$bundle/rpm/preview-pro-max-$version-1.$(uname -m).rpm"
test "$(rpm -qp --qf '%{ARCH}' "$rpm_file")" = "$(uname -m)"
provides=$(rpm -qp --qf '[%{PROVIDENAME}\n]' "$rpm_file")
if grep -Fxq -e 'application(Preview' -e 'Pro' -e 'Max.desktop)' <<<"$provides"; then
  echo "RPM split the legacy desktop filename into package capabilities" >&2
  exit 1
fi
file "$binary"
ldd "$binary"
stat -c '%n %s bytes' "$deb" "$rpm_file"

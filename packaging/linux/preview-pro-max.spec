Name: preview-pro-max
Version: %{app_version}
Release: 1
Summary: Preview Pro Max PDF viewer
License: AGPL-3.0-or-later
URL: https://github.com/monoterne/PreviewProMax
Requires: libwayland-client, libxcb, vulkan-loader, xdg-utils
Recommends: xdg-desktop-portal, mesa-vulkan-drivers

# keep the hidden launcher for existing pins but skip rpm capability generation because it
# splits names at spaces
%global __provides_exclude_from ^%{_datadir}/applications/Preview[[:space:]]Pro[[:space:]]Max[.]desktop$

%description
Read, search and annotate PDFs.

%install
mkdir -p "%{buildroot}"
cp -a "%{app_files}" "%{buildroot}/usr"

%files
/usr/bin/preview-pro-max
/usr/share/applications/preview-pro-max.desktop
"/usr/share/applications/Preview Pro Max.desktop"
/usr/share/icons/hicolor/*/apps/preview-pro-max.png
%doc /usr/share/doc/preview-pro-max

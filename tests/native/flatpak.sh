#!/usr/bin/env bash
# Exercise the release exporter with a throwaway key and a local-only remote.
set -euo pipefail
deb=$1
id=com.previewpromax.viewer
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export GNUPGHOME="$work/keys" FLATPAK_USER_DIR="$work/flatpak"
export XDG_DATA_HOME="$work/data" XDG_CONFIG_HOME="$work/config" XDG_CACHE_HOME="$work/cache"
export XDG_RUNTIME_DIR="$work/runtime"
mkdir -m 700 "$GNUPGHOME" "$XDG_RUNTIME_DIR"
gpg --batch --pinentry-mode loopback --passphrase '' --quick-generate-key 'CI <ci@example.invalid>' rsa2048 sign 1d
fingerprint=$(gpg --batch --list-keys --with-colons | awk -F: '$1=="fpr" {print $10; exit}')
packaging/export-flatpak.sh "$deb" "$work/channel" "$fingerprint"
ostree --repo="$work/channel/repo" fsck
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --gpg-import="$work/channel/release.gpg" ci "file://$work/channel/repo"
flatpak install --noninteractive --user ci "$id"
test "$(flatpak info --user --show-ref "$id")" = "app/$id/$(uname -m)/stable"
flatpak run --user "$id" --smoke-test

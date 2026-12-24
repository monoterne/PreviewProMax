# Publishing an update

All three channels follow versioned releases. Users receive a new build when the maintainer publishes it to their channel and their package manager checks for updates.

## Source and notices

Build from a clean versioned commit. Attach the workflow's `PreviewProMax-source.tar.gz` beside all downloads on the release. `packaging/source.sh` combines the committed sources with locked Rust dependencies and a Cargo configuration for building without network access. Check the extracted archive with `cargo build --offline --locked --release` using an installed Rust toolchain, C++ tools and libclang. Keep the licenses, `NOTICE` and `THIRD-PARTY.txt.gz` with the downloads. Retain the matching source for each distributed version.

## macOS installers

The desktop workflow builds and tests two disk images. Attach `PreviewProMax-mac-legacy.dmg` for macOS 15 and `PreviewProMax-mac-adaptive.dmg` for macOS 26+ to the GitHub release alongside the Homebrew ZIPs.

## Homebrew

1. Build the two Apple silicon app ZIPs from the same versioned source using `cargo xtask dist legacy` and `cargo xtask dist adaptive` in the desktop workflow. Verify each extracted app with `codesign --verify --deep --strict`.
2. Attach `PreviewProMax-mac-legacy.app.zip` and `PreviewProMax-mac-adaptive.app.zip` to the upstream GitHub release tagged `vVERSION`. Keep versioned assets immutable so existing cask checksums continue to verify.
3. Clone or update the tap. From the application source checkout, run the helper with the version, ZIP directory and tap checkout.

```sh
packaging/update-cask.sh "$version" "$release_assets" "$tap_checkout"
```

Review the version and both SHA-256 values, commit the updated cask and push it to the tap's main branch. Homebrew fetches the new version on the next update. [Homebrew tap maintenance](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap)

## WinGet

Attach both Windows NSIS installers to the stable GitHub release as `Preview_Pro_Max_VERSION_x64-setup.exe` and `Preview_Pro_Max_VERSION_arm64-setup.exe`. Before the first native release, update the license and viewer description in the [WinGet distribution repository](https://github.com/monoterne/preview-pro-max-winget) to reflect AGPL-3.0-or-later, GPUI and MuPDF. Run that repository's manifest generator with the release tag `vVERSION`.

Commit the generated manifest and push it to the distribution repository's main branch. Its publishing workflow signs the index, checks installer selection on x64 and ARM64, and deploys to GitHub Pages. On Windows with the source configured, refresh it with `winget source update --name preview-pro-max` and check the new version with `winget show --id Monoterne.PreviewProMax --exact --source preview-pro-max --versions`.

## Flatpak

Use a Linux machine with Flatpak, OSTree, GnuPG, dpkg and the AppStream Compose addon. Use the amd64 and arm64 release debs from the same desktop workflow run. Clone the distribution repository and pull its latest main before exporting so the new commits extend the installed stable refs. [Flatpak repository hosting](https://docs.flatpak.org/en/latest/hosting-a-repository.html)

```sh
git clone https://github.com/monoterne/preview-pro-max-flatpak.git
channel="$PWD/preview-pro-max-flatpak"
fingerprint=$(cat "$channel/signing-fingerprint")
packaging/export-flatpak.sh "$amd64_deb" "$channel" "$fingerprint"
packaging/export-flatpak.sh "$arm64_deb" "$channel" "$fingerprint"
ostree --repo="$channel/repo" fsck
```

If the public release uses a short version such as `0.3`, pass it as the fourth argument to both exports. The script validates it against the deb version (in this example, `0.3.0`).

The signing key must be available to the publishing GnuPG keyring. The original publisher's backup is stored as a base64-encoded secret key in the macOS login Keychain under the service `Preview Pro Max Flatpak signing key`, account `monoterne`. To import it into a trusted Linux signing machine, pipe the Keychain value directly over SSH.

```sh
security find-generic-password -s 'Preview Pro Max Flatpak signing key' -a monoterne -w |
  base64 -D | ssh "$signing_host" gpg --batch --import
```

Commit the resulting distribution changes together and push to main. The stable remote URL and public key let existing installations verify and apply the update. On a test installation, run `flatpak update --user com.previewpromax.viewer` and compare `flatpak info --show-commit com.previewpromax.viewer` with `flatpak remote-info --show-commit preview-pro-max com.previewpromax.viewer`.

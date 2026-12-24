# Publishing an update

## Source and notices

Build from a clean versioned commit. Attach the workflow's `PreviewProMax-source.tar.gz` beside all downloads on the release. `packaging/source.sh` combines the committed sources with locked Rust dependencies and a Cargo configuration for building without network access. Check the extracted archive with `cargo build --offline --locked --release` using an installed Rust toolchain, C++ tools and libclang. Keep the licenses, `NOTICE` and `THIRD-PARTY.txt.gz` with the downloads. Retain the matching source for each distributed version.

## GitHub Releases

Attach the desktop workflow’s downloads from the same commit to the release tagged `vVERSION`. Keep published versioned assets immutable.

- For Apple silicon, include `PreviewProMax-mac-legacy.dmg` for macOS 15 and `PreviewProMax-mac-adaptive.dmg` for macOS 26+, plus the matching `.app.zip` archives.
- For Windows, include `Preview_Pro_Max_VERSION_x64-setup.exe` and `Preview_Pro_Max_VERSION_arm64-setup.exe` alongside `PreviewProMax-portable.exe` and `PreviewProMax-arm64-portable.exe`.
- For Linux, include the Ubuntu debs and Fedora RPMs for x86-64 and ARM64.

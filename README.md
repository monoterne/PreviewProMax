<div align="center">
  <img src="packaging/icons/128x128@2x.png" alt="Preview Pro Max logo" width="128" height="128">
  <h1>Preview Pro Max</h1>
</div>

A desktop PDF viewer for macOS, Windows, and Linux built with [GPUI Kit](https://github.com/longbridge/gpui-kit) and [MuPDF](https://mupdf.com/). The viewer shares a PDF canvas across platforms and uses native toolbars on macOS (AppKit) and Windows 11 (WinUI 3 via [Windows Reactor](https://github.com/microsoft/windows-rs)). The native viewer is distributed under the [GNU AGPLv3 or later](LICENSE). See [third-party notices](NOTICE).

![Tide Atlas in Preview Pro Max with the macOS Liquid Glass toolbar, split diagonally between light mode on the left and dark mode on the right](docs/images/tide-atlas-liquid-glass.webp)

## Install and update

**macOS** (Apple Silicon, macOS 15 or later for the native viewer)

```sh
brew tap monoterne/preview-pro-max
brew install --cask monoterne/preview-pro-max/preview-pro-max
```

To update, run `brew upgrade --cask preview-pro-max`.

For a manual install, open the [disk image](#build) for your version of macOS (`legacy` for macOS 15 or `adaptive` for macOS 26+). Drag **Preview Pro Max** to **Applications**, then eject the disk image.

> [!IMPORTANT]
> The macOS app uses an ad hoc signature and ships without Apple Developer ID signing or notarization. Gatekeeper may block it on first launch. After trying to open it, go to **System Settings → Privacy & Security** and select **Open Anyway** if you trust the download. See [Apple's Gatekeeper instructions](https://support.apple.com/en-us/102445).

The following Terminal command removes the app's quarantine attribute. Use it for copies installed through Homebrew or downloaded from [GitHub Releases](https://github.com/monoterne/PreviewProMax/releases).

```sh
xattr -dr com.apple.quarantine "/Applications/Preview Pro Max.app"
```

Use the app's actual path if you installed it outside `/Applications`, then open it again.

To open all PDFs in Preview Pro Max by default, launch the installed app and choose **Preview Pro Max → Make Default PDF Viewer…**. Confirm the change if macOS asks. You can also select a PDF in Finder, choose **File → Get Info**, select **Preview Pro Max** under **Open with**, then click **Change All…**.

**Windows** (x64 and ARM64)

WinGet uses the project's self-signed certificate to verify the source index and selects the installer for your PC. To verify the certificate fingerprint and add the source, follow the [WinGet source setup](https://github.com/monoterne/preview-pro-max-winget#preview-pro-max-winget-source).

```powershell
winget install --id Monoterne.PreviewProMax --exact --source preview-pro-max
```

To update, run `winget upgrade --id Monoterne.PreviewProMax --exact --source preview-pro-max`.

The Windows installers are unsigned, so Microsoft Defender SmartScreen may show **Windows protected your PC**. If you trust the installer you obtained from the project's releases, select **More info → Run anyway** if offered. See [Microsoft's SmartScreen guidance](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation).

**Linux**

Flatpak is available for x86-64 and ARM64. It verifies releases with the GPG key included in the [project's Flatpak remote configuration](https://raw.githubusercontent.com/monoterne/preview-pro-max-flatpak/main/preview-pro-max.flatpakrepo).

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists preview-pro-max https://raw.githubusercontent.com/monoterne/preview-pro-max-flatpak/main/preview-pro-max.flatpakrepo
flatpak install --user preview-pro-max com.previewpromax.viewer
flatpak run com.previewpromax.viewer
```

To update, run `flatpak update --user com.previewpromax.viewer`.

## Build

Install [Rust stable](https://rustup.rs/). Use Xcode Command Line Tools on macOS or the [Linux build packages](.github/workflows/build.yml) on Ubuntu.

On Windows, install **Desktop development with C++** in Visual Studio Installer, including the Windows SDK, MSVC tools for your architecture and **C++ Clang Compiler for Windows**. Use native x64 or ARM64 Rust with the MSVC toolchain. In PowerShell, run `. .\packaging\windows-tools.ps1` before building. Install NSIS to package the installer.

```sh
cargo run --locked           # launch the viewer
cargo xtask dist             # package for the host os
cargo xtask dist legacy      # use the macos 15 icon even on macos 26+
```

Downloads appear in `target/release/bundle/`. Each macOS build produces a DMG installer and an app ZIP for Homebrew. macOS 26+ builds use the adaptive icon by default. The [publishing guide](packaging/README.md) covers release sources and package channels.

On Windows 11, the native toolbar uses the installed Windows App Runtime 2.6.4 or newer in the 2.x family, matching the viewer's architecture. The viewer keeps the GPUI Kit toolbar if the runtime is unavailable. Only the top toolbar uses acrylic when Windows transparency effects and DirectComposition are available. The tab strip, New Tab page and sidebar stay opaque. Restart the viewer after changing transparency settings.

To run the GPUI Kit toolbar on Windows or macOS, use `cargo run --locked --features gpui-toolbar`. All toolbars use the same PDF canvas, commands and shortcuts.

To preview the classic AppKit toolbar on a newer Mac with the macOS 15.2 SDK installed, run `SDKROOT="$(xcrun --sdk macosx15.2 --show-sdk-path)" cargo xtask dist legacy`. The `legacy` option selects the icon. AppKit uses the linked SDK and the running macOS version to choose the toolbar appearance.

| GitHub Actions artifact | Contents |
| --- | --- |
| `PreviewProMax-mac-legacy.dmg` | macOS 15 installer |
| `PreviewProMax-mac-adaptive.dmg` | macOS 26+ installer |
| `PreviewProMax-mac-legacy.app.zip` | macOS 15 app |
| `preview-pro-max-mac-adaptive` | macOS 26+ app ZIP |
| `preview-pro-max-win`, `preview-pro-max-win-arm64` | `-setup.exe` and `-portable.exe` |
| `preview-pro-max-linux`, `preview-pro-max-linux-arm64` | Ubuntu 24.04 · `sudo apt install ./*.deb` |
| `preview-pro-max-linux-fedora`, `preview-pro-max-linux-arm64-fedora` | Fedora 44 · `sudo dnf install ./*.rpm` |

## Tests

```sh
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo xtask test-native      # build and test the release on a graphical desktop
```

## Keyboard shortcuts

The viewer follows the system theme. Press `D` or click the moon to switch all windows until the system theme changes or the app restarts. The native toolbars have separate controls for light pages and image inversion.

On macOS and Windows, click **+** after the last tab to add a tab or the overlapping windows at the far right of the tab strip to open a separate window. Both actions are available with just one tab and when tabs scroll.

On the native macOS and Windows toolbars, click the page count to jump to a page or the zoom percentage to fit the page width. On Windows, press `F6` to focus the WinUI toolbar, use `Tab` or `Shift+Tab` to move between controls and press `Escape` to return to the PDF.

Click **Drawing tools** or press `A` to open the toolbar below the tabs. Pick a tool to start, then switch tools directly. Click the active tool again or choose the arrow to return to text selection. **Done**, `X` or `Escape` closes the toolbar. Each tab remembers its tool, colors and line width while it stays open.

Pencil starts in red and Highlighter starts in yellow. Drag across text with Highlighter, Underline or Strikethrough to mark several passages in a row. To mark just one passage, select the text first and then choose a text tool or a highlight color.

With focus in the drawing toolbar, use the arrow keys to move between controls and `Enter` or `Space` to activate one. On macOS, the **Markup** menu also lists the tools.

Use Command (⌘) for Mod on macOS and Ctrl on Windows and Linux.

| Action | Shortcut |
| --- | --- |
| Open PDF | Mod+O |
| New tab / window | Mod+T / Mod+N |
| Close tab / window | Mod+W / Mod+Shift+W |
| Switch to next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Find in document | Mod+F |
| Next / previous match | F3 / Shift+F3 |
| Previous / next page | Left / Right or Page Up / Page Down |
| Zoom in / out | Mod+Plus / Mod+Minus |
| Toggle sidebar | B |
| Show page thumbnails | T |
| Show table of contents | O |
| Focus page number | G |
| Fit width | V |
| Rotate pages clockwise | Shift+R |
| Toggle dark mode | D |
| Toggle light PDF pages in dark mode | L |
| Toggle image inversion on dark PDF pages | I |
| Toggle Drawing Tools | A |
| Pencil | P |
| Rectangle | R |
| Circle | C |
| Highlighter | M |
| Eraser | E |
| Tool color (red / green / blue / yellow / pink / black / white) | 1 / 2 / 3 / 4 / 5 / 6 / 7 |
| Drawing line width (thin / medium / thick) | 8 / 9 / 0 |
| Close Drawing Tools | X or Escape |
| Undo / redo | Mod+Z / Mod+Shift+Z |
| Highlight yellow | Shift+Y |
| Highlight green | Shift+G |
| Highlight blue | Shift+B |
| Highlight pink | Shift+P |
| Underline | U |
| Strikethrough | S |
| Remove markup | Shift+Backspace |

<div align="center">
  <img src="src-tauri/icons/128x128@2x.png" alt="Preview Pro Max logo" width="128" height="128">
  <h1>Preview Pro Max</h1>
</div>

A desktop PDF viewer for macOS, Windows, and Linux, built with Tauri and [Mozilla PDF.js](https://mozilla.github.io/pdf.js/) (Apache 2.0).

## Install and update

**macOS** (Apple Silicon, macOS 11 or later)

On Big Sur, install the available Safari updates for the system webview.

```sh
brew tap monoterne/preview-pro-max
brew install --cask monoterne/preview-pro-max/preview-pro-max
```

To update, run `brew upgrade --cask preview-pro-max`.

**Windows** (x64 and ARM64)

Follow the [WinGet source setup](https://github.com/monoterne/preview-pro-max-winget#preview-pro-max-winget-source) to trust the signing certificate and add the source. WinGet selects the installer for your PC.

```powershell
winget install --id Monoterne.PreviewProMax --exact --source preview-pro-max
```

To update, run `winget upgrade --id Monoterne.PreviewProMax --exact --source preview-pro-max`.

**Linux**

Flatpak is available for x86-64 and ARM64.

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists preview-pro-max https://raw.githubusercontent.com/monoterne/preview-pro-max-flatpak/main/preview-pro-max.flatpakrepo
flatpak install --user preview-pro-max com.previewpromax.viewer
flatpak run com.previewpromax.viewer
```

To update, run `flatpak update --user com.previewpromax.viewer`.

## Development

Install [Bun](https://bun.sh/) and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
bun install
bun run dev
bun run dev --config src-tauri/tauri.macos.legacy.conf.json # macOS legacy build
```

## Build

```sh
bun run typecheck
bun run dist:mac # macOS .app
bun run dist:mac --config src-tauri/tauri.macos.legacy.conf.json --target aarch64-apple-darwin # macOS legacy build
bun run dist:linux # Linux .deb and .rpm
bun run dist:win # Windows NSIS installer and portable .exe
```

Build outputs go to `src-tauri/target/release/bundle/`. The Windows portable build is `src-tauri/target/release/preview-pro-max.exe` and requires WebView2. The NSIS installer can install WebView2.

GitHub Actions publishes the platform downloads. On macOS 15 or earlier, extract `PreviewProMax-mac-legacy.app.zip`.

| Windows architecture | CI artifact | Portable executable |
| --- | --- | --- |
| x64 | `preview-pro-max-win` | `PreviewProMax-portable.exe` |
| ARM64 | `preview-pro-max-win-arm64` | `PreviewProMax-arm64-portable.exe` |

Each Windows artifact includes an NSIS `-setup.exe` installer.

On x86-64 Linux, extract the artifact and run the install command from that directory.

| Distribution | CI artifact | Install |
| --- | --- | --- |
| Ubuntu 24.04 | `preview-pro-max-linux` | `sudo apt install ./*.deb` |
| Fedora 44 | `preview-pro-max-linux-fedora` | `sudo dnf install ./*.rpm` |

## Tests

```sh
bun test
bunx playwright install webkit chromium
bun run test:ui
```

On macOS, also run the native webview test.

```sh
bun run build:web
bun run test:native
```

## Keyboard shortcuts

| Action | macOS | Windows and Linux |
| --- | --- | --- |
| Open files | ⌘O | Ctrl+O |
| New tab | ⌘T | Ctrl+T |
| New window | ⌘N | Ctrl+N |
| Close tab (last tab closes window) | ⌘W | Ctrl+W |
| Close window | ⌘⇧W | Ctrl+Shift+W |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Quit | ⌘Q | — |
| Tile window | Fn+Ctrl+arrow key | — |
| Toggle sidebar | B | B |
| Show page thumbnails | T | T |
| Show table of contents | O | O |
| Previous page | Page Up or ← | Page Up or ← |
| Next page | Page Down or → | Page Down or → |
| Focus page number | G | G |
| Go to the entered page number | Enter in the page field | Enter in the page field |
| Zoom in | ⌘+ or ⌘= | Ctrl++ or Ctrl+= |
| Zoom out | ⌘− | Ctrl+− |
| Fit width | V | V |
| Rotate pages clockwise | Shift+R | Shift+R |
| Find | ⌘F | Ctrl+F |
| Next Find match | F3 or Enter in Find | F3 or Enter in Find |
| Previous Find match | Shift+F3 or Shift+Enter in Find | Shift+F3 or Shift+Enter in Find |
| Toggle dark mode | D | D |
| Toggle light PDF pages in dark mode | L | L |
| Toggle image inversion on dark PDF pages | I | I |
| Toggle Drawing Tools | A | A |
| Pencil | P | P |
| Rectangle | R | R |
| Circle | C | C |
| Show or hide Highlighter options | M | M |
| Eraser | E | E |
| Tool color (red / green / blue / yellow / pink / black / white) | 1 / 2 / 3 / 4 / 5 / 6 / 7 | 1 / 2 / 3 / 4 / 5 / 6 / 7 |
| Drawing line width (thin / medium / thick) | 8 / 9 / 0 | 8 / 9 / 0 |
| Stop drawing | X | X |
| Undo a drawing, erasure, or text markup | ⌘Z | Ctrl+Z |
| Redo a drawing, erasure, or text markup | ⇧⌘Z | Ctrl+Shift+Z or Ctrl+Y |
| Highlight yellow | Shift+Y | Shift+Y |
| Highlight green | Shift+G | Shift+G |
| Highlight blue | Shift+B | Shift+B |
| Highlight pink | Shift+P | Shift+P |
| Underline | U | U |
| Strikethrough | S | S |
| Remove markup | Shift+Backspace | Shift+Backspace |
| Dismiss a tool popup or exit the active drawing tool | Esc | Esc |
| Submit / cancel PDF password prompt | Enter / Esc | Enter / Esc |

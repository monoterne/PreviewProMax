# Preview Pro Max

A desktop PDF viewer for macOS, Windows and Linux. It uses Mozilla PDF.js and build with Tauri.

## Install and update

**macOS.** (Apple Silicon only)

```sh
brew tap monoterne/preview-pro-max
brew install --cask monoterne/preview-pro-max/preview-pro-max
```

Homebrew automatically selects the adaptive icon build on macOS 26 Tahoe and later and the legacy icon build on macOS 11 through 15.

To update, run `brew upgrade --cask preview-pro-max`.

**Linux.**
The signed Flatpak repository provides the stable app for x86-64 and ARM64.
Flathub supplies its GNOME runtime.

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists preview-pro-max https://raw.githubusercontent.com/monoterne/preview-pro-max-flatpak/main/preview-pro-max.flatpakrepo
flatpak install --user preview-pro-max com.previewpromax.viewer
flatpak run com.previewpromax.viewer
```

To update, run `flatpak update --user com.previewpromax.viewer`. You can also use a software center with Flatpak support.

## Screenshots

| Light mode | Dark mode |
| --- | --- |
| ![Light mode page](docs/screenshots/viewer-light.png) | ![Dark mode page](docs/screenshots/viewer-dark.png) |
| ![New tab in light mode with previously open windows](docs/screenshots/new-tab-light.png) | ![New tab in dark mode with previously open windows](docs/screenshots/new-tab-dark.png) |

## Features
- Open PDFs, including password protected PDFs, from the file picker, drag and drop, or the operating system's PDF file association; unsupported files show a clear error
- Page thumbnails, nested table of contents, page navigation, zoom, fit width, and rotation
- Find every occurrence of readable text and select a result
- Light and dark mode for the app, PDF pages, and thumbnails, with an option to keep embedded image colors in dark mode
- Lazy rendering with offscreen canvas eviction and a page raster limit
- Restore open windows and their document tabs after restarting the app

PDF.js opens PDF documents, including PDFs whose names do not end in `.pdf`. The app accepts any file from the picker or a drop so PDF.js can validate it, then reports unsupported files without closing the current document.

## Development

Install [Bun](https://bun.sh/) and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/), including Rust and the platform's development tools.

```sh
bun install
bun run dev
bun run dev --config src-tauri/tauri.macos.legacy.conf.json # for macOS for legacy build
```

## Build

```sh
bun run typecheck
bun run dist:mac # on macOS, .app
bun run dist:mac --config src-tauri/tauri.macos.legacy.conf.json --target aarch64-apple-darwin # on macOS for legacy build
bun run dist:linux # on Linux, .deb and .rpm packages
bun run dist:win # on Windows, NSIS installer and portable .exe
```

The native outputs are in `src-tauri/target/release/bundle/`. On Windows, `src-tauri/target/release/preview-pro-max.exe` is the portable executable and requires the system WebView2 runtime. The NSIS installer can download WebView2 if it is missing. The GitHub Actions desktop workflow publishes downloads for each platform.

| Windows architecture | CI artifact | Portable executable |
| --- | --- | --- |
| x64 | `preview-pro-max-win` | `PreviewProMax-portable.exe` |
| ARM64 | `preview-pro-max-win-arm64` | `PreviewProMax-arm64-portable.exe` |

Each Windows artifact also contains an NSIS `-setup.exe` installer for that architecture.

For x86-64 Linux, unzip the artifact for your distribution and run its install command from that directory.

| Distribution | CI artifact | Install |
| --- | --- | --- |
| Ubuntu 24.04 | `preview-pro-max-linux` | `sudo apt install ./*.deb` |
| Fedora 44 | `preview-pro-max-linux-fedora` | `sudo dnf install ./*.rpm` |

The package manager installs the system WebKitGTK 4.1 runtime. Open Preview Pro Max from the applications menu, use **Open With** on PDFs, or pass one or more file paths to `preview-pro-max`.

On macOS 15 and prior, download `PreviewProMax-mac-legacy.app.zip` from the workflow's Artifacts section and double-click it in Finder to extract `Preview Pro Max.app`.

macOS builds use an ad-hoc signature. Public distribution without installation prompts requires an Apple Developer ID and notarization.

PDF rendering is provided by [Mozilla PDF.js](https://mozilla.github.io/pdf.js/) under the Apache 2.0 license.

## Tabs and windows

Opening files adds document tabs. The picker and drag and drop accept multiple files. Each tab keeps its page position, zoom, rotation, and Find results. Use the **+** button for an empty tab and **New window** at the right of the tab bar for an independent window.

On launch, previously open windows reopen with their PDF tabs, selected tab, page, zoom, rotation, and scroll position. Empty tabs and new empty windows list saved windows; choose one to reopen its PDFs. Files that have moved or been deleted are skipped.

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
| Eraser | E | E |
| Drawing color (red / blue / green / black / white) | 1 / 2 / 3 / 4 / 5 | 1 / 2 / 3 / 4 / 5 |
| Drawing line width (thin / medium / thick) | 6 / 7 / 8 | 6 / 7 / 8 |
| Stop drawing | X | X |
| Toggle Markup | M | M |
| Highlight yellow | Shift+Y | Shift+Y |
| Highlight green | Shift+G | Shift+G |
| Highlight blue | Shift+B | Shift+B |
| Highlight pink | Shift+P | Shift+P |
| Underline | U | U |
| Strikethrough | S | S |
| Remove markup | Shift+Backspace | Shift+Backspace |
| Dismiss a tool popup or exit the active drawing tool | Esc | Esc |
| Submit / cancel PDF password prompt | Enter / Esc | Enter / Esc |

Hover over a control to see its shortcut. Drawing and markup popups also show the keys beside each tool. Color and line-width shortcuts are available while a drawing tool is active or the Drawing Tools popup is open. Markup shortcuts apply to selected PDF text.

Renderer regression checks use development-only browser tooling, which is excluded from the app:

```sh
bunx playwright install webkit chromium
bun run test:ui
```

The browser checks use the production build and simulate older webview APIs. On macOS, also run the native webview check:

```sh
bun run build:web
bun run test:native
```

PDF.js's compatibility renderer and worker preserve embedded fonts on older system webviews. A small stream compatibility layer supports text extraction on macOS 15. Extraction errors are reported rather than shown as an empty result set.

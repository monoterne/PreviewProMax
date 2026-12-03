# Preview Pro Max

## Workflow

- Use short, lowercase `type: summary` commit subjects and workflow run names. Inspect Actions runs or artifacts only when asked.
- Use Bun and Node 24-based GitHub Actions. Keep CI read-only and test production builds on pushes and PRs to `main`, including Dependabot.
- Use Tauri's system webview. Keep development runtimes out of the app. Preserve the size-optimized Rust release profile and [download formats](README.md#build).
- Keep the README to basic info, install/build/test instructions, and hotkeys. Sync shortcuts with their UI hints, macOS menu bindings, and README table. Update all locale catalogs for new UI text.

## Verification

- For renderer changes, run `bun run typecheck`, `bun test`, and `bun run build:web`. For viewer changes, also run `bun run test:ui` in WebKit and Chromium. On macOS, run `bun run test:native` after the web build.
- For native, packaging, or dependency changes, run the host's `bun run dist:mac`, `bun run dist:win`, or `bun run dist:linux` and verify the artifacts.
- After rendering changes, check bundle size and long-PDF scrolling. After visual changes, check pages and thumbnails in both themes, narrow windows, and keyboard access.
- Use synthetic PDF fixtures with redistributable fonts. Keep user PDFs and extracted pages out of Git.

## Viewer invariants

- Load the [stream shim](src/compatibility.ts) before PDF.js. Use the legacy renderer, viewer, and worker together. When upgrading PDF.js, verify the [patch](patches/) against the new version and update `package.json` and `bun.lock` together. Test missing APIs in the window and worker with an embedded CFF font.
- Render pages and thumbnails lazily. Cap rasters, cancel stale renders, and evict offscreen canvases. Use strip processing to preserve image colors in dark mode.
- Apply PDF.js Find offsets to rendered text items, including empty items and line endings. Report extraction errors, cancel stale searches and navigation, and resolve matches before scrolling.
- Keep document state per tab and the worker and file-open queue per window. Release inactive canvases and destroy closed documents. Use native drops and open OS files as tabs in the focused window. Let PDF.js validate files and preserve the current document on failure.
- Store annotations separately from the source PDF, keyed by fingerprint when available. Preserve older saved annotations, persist edits and undo/redo through the same path, and invalidate stale history when another window changes annotations.
- Keep windows hidden until the themed renderer is ready. Reuse theme tokens and native controls. Keep the toolbar fixed and inputs and sidebar tabs mounted.

## Releases

- When asked to release, sync the version in `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and `src-tauri/Cargo.lock`. Push the commit to `main`, then build and verify its artifacts before pushing the `vVERSION` tag.
- Publish the artifacts and changes since the last release on GitHub. Follow the [publishing guide](packaging/README.md) to publish the same version to Homebrew, signed Flatpak stable for x86_64 and aarch64, and signed WinGet for x64 and ARM64. Verify GitHub and all package channels.
- Keep macOS version selection in the [Homebrew cask generator](packaging/update-cask.sh).

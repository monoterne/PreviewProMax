# Preview Pro Max

## Workflow

- Use short, lowercase `type: summary` commit subjects and workflow run names. Inspect Actions runs or artifacts only when asked.
- Use Bun and Node 24 actions. Keep the CI token read-only and test production builds on pushes and PRs to `main`, including Dependabot.
- Use Tauri's system webview. Keep development runtimes out of the app. Preserve the size-optimized Rust release profile and [download formats](README.md#build).
- Keep macOS version selection in the [Homebrew cask generator](packaging/update-cask.sh).

## Verification

- For renderer changes, run `bun run typecheck`, `bun test`, and `bun run build:web`. For viewer changes, also run `bun run test:ui` in WebKit and Chromium. On macOS, run `bun run test:native` after the web build.
- For native, packaging, or dependency changes, run the host's `bun run dist:mac`, `bun run dist:win`, or `bun run dist:linux` and verify the artifacts.
- Check bundle size and long-PDF scrolling after rendering changes. Review light and dark pages and thumbnails, narrow windows, and keyboard access after visual changes.
- Commit generated PDF fixtures with redistributable fonts. Keep user PDFs and extracted pages out of the repo.

## Viewer invariants

- Load the stream shim before PDF.js. Use the legacy renderer, viewer, and worker together. Test missing APIs in the window and worker with an embedded CFF font.
- Render pages and thumbnails lazily. Cap rasters, cancel stale renders, and evict offscreen canvases. Use strip processing to preserve image colors in dark mode.
- Apply PDF.js Find offsets to rendered text items, including empty items and line endings. Report extraction errors, cancel stale searches and navigation, and resolve matches before scrolling.
- Keep document state per tab and the file-open queue and worker per window. Release inactive canvases and destroy closed documents.
- Use native drops. Open OS files as tabs in the focused window. Let PDF.js validate files and preserve the current document on failure.
- Keep windows hidden until the themed renderer is ready. Reuse theme tokens and native controls. Keep the toolbar fixed and inputs and sidebar tabs mounted.

## Releases

- When asked to release, bump the version and push the commit to `main`. Build and verify its artifacts before pushing the `vVERSION` tag.
- Publish the artifacts and changes since the last release on GitHub. Follow the [publishing guide](packaging/README.md) to publish the same version to Homebrew and signed Flatpak stable for x86_64 and aarch64. Verify all three channels.

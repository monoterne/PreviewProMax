# Preview Pro Max

## Workflow

- Use Bun, Node 24-based GitHub Actions, and short, lowercase `type: summary` commit subjects and workflow run names. Keep CI read-only, run production builds for pushes and PRs to `main` including Dependabot, and inspect Actions runs or artifacts only when asked.
- Keep Tauri's system webview, size-optimized Rust releases, and the [download formats](README.md#build). Ship without development runtimes.
- Keep the README brief. Sync shortcut changes with UI hints, macOS menus, and the README's app-specific shortcuts. Translate new UI text in every locale.

## Verification

- For renderer changes, run `bun run typecheck`, `bun test`, and `bun run build:web`. On macOS, follow the web build with `bun run test:native`. For viewer changes, also run `bun run test:ui` in WebKit and Chromium.
- For native, packaging, or dependency changes, run the host's `dist:mac`, `dist:win`, or `dist:linux` Bun script and verify the artifacts.
- Check bundle size and long-PDF scrolling after rendering changes. Check pages and thumbnails in both themes, narrow windows, and keyboard access after visual changes.
- Keep user PDFs and extracted pages out of Git. Use synthetic fixtures with redistributable fonts.

## Compatibility

- Load [compatibility shims](src/compatibility.ts) before PDF.js in the window and both workers. Use matching legacy builds. On upgrades, check [asset preparation](scripts/prepare-pdfjs.ts), update `package.json` and `bun.lock` together, and test missing APIs with the embedded CFF fixture.
- Let PDF.js validate files and preserve the current document if an open fails. Keep annotations separate from source PDFs and compatible with older saves.

## Releases

- When cutting a release, sync the version in `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and `src-tauri/Cargo.lock`. Push to `main` and verify the build artifacts before pushing the `vVERSION` tag.
- Publish the artifacts and changes since the last release on GitHub. Follow the [publishing guide](packaging/README.md) to publish and verify the same version on every package channel.

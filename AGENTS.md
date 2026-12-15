# Preview Pro Max

## Workflow

- Use Bun, Node 24-based GitHub Actions, and short, lowercase `type: summary` commit subjects and workflow run names. Keep CI read-only, run production builds for pushes and PRs to `main` including Dependabot, and inspect Actions runs or artifacts only when asked.
- Use GPUI and MuPDF. Preserve size-optimized Rust releases, and the [download formats](README.md#build). Ship without development runtimes.
- Keep the README brief. Sync shortcut changes with UI hints, macOS menus, and the README's app-specific shortcuts. Translate new UI text in every locale.

## Verification

- Run `bun run typecheck`, `cargo fmt --check`, and `bun run test`. For viewer changes run `bun run build` then `bun run test:native` on a desktop with graphics support.
- For native, packaging, or dependency changes, run the host's `dist:mac`, `dist:win`, or `dist:linux` Bun script and verify the artifacts.
- Check bundle size and long-PDF scrolling after rendering changes. Check pages and thumbnails in both themes, narrow windows, and keyboard access after visual changes.
- Keep user PDFs and extracted pages out of Git. Use synthetic fixtures with redistributable fonts.

## Compatibility

- Keep each document on its own worker. Render pages and thumbnails lazily. Cap rasters, cancel stale work, and evict offscreen textures. Preserve image colors on dark pages when requested.
- Keep text selection and search offsets aligned with the same glyphs. Report extraction errors, cancel stale searches and navigation, and resolve matches before scrolling.
- Keep document state per tab and the file-open queue per window. Release inactive surfaces and destroy closed documents. Use native drops and open OS files as tabs in the focused window.
- Let MuPDF validate files and preserve the current document if an open fails. Keep annotations separate from source PDFs and compatible with older saves.

## Releases

- When cutting a release, sync the version in `package.json`, `Cargo.toml`, and `Cargo.lock`. Push to `main` and verify the build artifacts before pushing the `vVERSION` tag.
- Publish the artifacts, corresponding source archive and changes since the last release on GitHub. Follow the [publishing guide](packaging/README.md) to publish and verify the same version on every package channel.

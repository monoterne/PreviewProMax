# Preview Pro Max

- Keep comments in every file concise, lowercase and free of periods, including comments in code examples.
- Run MuPDF on one worker per document. Render lazily, limit raster memory and cancel stale work.
- Keep state per tab and open queues per window. Preserve the active PDF on failed opens. Store annotations separately and keep older saves readable.
- Translate UI text in every locale. Sync shortcuts with hints, macOS menus and the [README](README.md#keyboard-shortcuts).
- Use synthetic PDFs with redistributable fonts. Never commit user documents or extracted pages.

## Checks and releases

- Create branches or open pull requests only when the user explicitly asks for them. A request to push does not authorize either action.
- Run `cargo fmt --all --check` and the [workspace checks](README.md#tests). For viewer changes, run `cargo xtask test-native` on a graphical desktop. Check both themes, narrow windows and keyboard access.
- Use short, lowercase `type: summary` commit subjects and workflow names. Keep CI read-only. Inspect Actions runs and artifacts only when asked.
- For native, packaging or dependency changes, run `cargo xtask dist` and verify the [host packages](README.md#build).
- Before tagging `vVERSION`, sync `Cargo.toml` and `Cargo.lock` and verify builds on `main`. Follow the [publishing guide](packaging/README.md) for source and package channels.

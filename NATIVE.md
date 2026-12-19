# Native Preview Pro Max

The compatibility target is the complete viewer at `ef6618e` (PR #25). Ship when the native app can replace that version for existing users. Any difference needs a recorded reason and verification. A faster rasterizer alone does not establish parity.

## User experience

- Match the toolbar, sidebar, tab strip, popovers, native title bar controls, welcome view, password prompt, drop overlay and toasts. Use the same icon paths, system font at 13 logical pixels, 4 px spacing grid, 48 px toolbar, 32 px controls, 8/12/20 px radii, circular buttons, fine borders, shadows and interaction states. Keep the 224 px sidebar, centered page controls and narrow layout. Compare 760, 960 and 1320 px windows at 1× and 2×.
- Match the light and dark colors in `src/style.css` at the reference commit. Dark viewer #1d1f22, panel #292c30, muted surface #222529, border #34383e, text #e7e9ed, accent #94b7fa, paper #232428. Follow system appearance until overridden. Persist appearance, light paper and image inversion independently. Match pages and thumbnails, including preserved image colors.
- Keep the existing languages, plural forms, labels, accessible names, shortcut hints, keyboard navigation, shortcuts and macOS menu actions. Protect text entry, composition, clipboard, modal focus and Escape behavior.
- Support multi-file open, startup paths, OS open events and native file drops in the focused window. Preserve active content after bad files or canceled passwords. Support encrypted documents, wrong-password retry and clear error feedback. Restore window frames, tabs and recent windows. Keep page, scroll, zoom, rotation, sidebar and Find state per tab.
- Preserve continuous scrolling, cursor-anchored wheel and pinch zoom, fit width on resize, page entry and arrows, page numbers, rotation, thumbnail navigation, nested outlines, named destinations and internal links. Keep existing external link policy.
- Support selectable, copyable text, ordered search results with snippets, all occurrences and current match highlights, wrapped navigation, split lines, hyphens, rotated pages, empty items, extraction failures and cancellation. Scroll to the actual hit.
- Support pencil, rectangle, circle, eraser, all palette colors and widths, highlights, underline, strikeout, removal, undo and redo across tab changes. Keep source PDFs untouched. Preserve fingerprint keys, previous saved markup and drawings, and invalidate stale history after another window edits the same document. Verify migration on copies of synthetic legacy data.

## Architecture and release gates

Use GPUI for native windows, controls, input and compositing. Use one pinned MuPDF engine via Rust for all document operations. Serialize access to each document, render off the UI thread, cap raster sizes, release offscreen data and cancel obsolete work. Bound CPU and GPU caches. Keep drawing coordinates in document space. Isolate engine, persistence and UI concerns. Include required licenses, attribution and matching buildable source for distributions.

Verify a production build on Apple Silicon macOS 15 with the legacy icon and 26+ with the adaptive icon, Windows x64 and ARM64 (portable and NSIS), Linux x64 and ARM64 (packages and Flatpak). Preserve identifiers, file associations and delivery channels. Use hosted runners outside macOS. Check signatures, architecture, minimum OS, icons, executable and archive sizes. Keep development tools out of downloads.

Use redistributable synthetic fixtures. Cover the behaviors in the reference browser and native tests, light and dark screenshots, narrow layouts, mouse and keyboard, long vector and scanned PDFs, rapid navigation, tab churn and persistence after relaunch. Record first paint, frame intervals, cache retention and executable sizes against the reference. Record any unverified behavior in the PR and leave the rewrite open for review.

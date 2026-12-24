# Desktop icons

`PreviewProMax.icon` is the editable Icon Composer project. The original artwork
combines a document, a framed blue and violet gradient, and a glass magnifier.
The text lines have their own layer so the dark page fill leaves them visible.

On macOS 26 and later, the app uses the layered project compiled into `Assets.car`.
The icon has Default and Dark appearances. Icon Composer also derives the
clear and tinted appearances from these layers. Windows and macOS 15
use the neutral flattened `icon.ico` and `icon.icns` respectively. These remain
legible against light and dark desktops. Legacy icon formats do not provide
the system appearance switching of the layered macOS icon.

Edit the layered artwork in `PreviewProMax.icon` with Apple's Icon Composer.
The flattened source for other desktops is `icon.svg`.

Windows File Explorer uses `pdf.ico` for PDFs associated with Preview Pro Max.
The executable embeds the app icon as resource 1 and the PDF icon as resource 2.
The installer selects resource 2 with `DefaultIcon` set to the executable path
followed by `,-2`. It leaves the user's default viewer unchanged.

Edit `pdf.svg` for sizes of 32 pixels and above. The 16, 20 and 24 pixel
frames use `pdf-small.svg` to keep the lettering legible.
Run `cargo xtask icons` from the repository root to regenerate the PNG and
Windows ICO files. On macOS this also builds the legacy ICNS with `iconutil`.

The checked-in catalog lets macOS builds use the adaptive icon with Command Line
Tools alone. The build verifies its source and catalog hashes before using it.
If the catalog is stale and `actool` is unavailable, `cargo run` uses the flat
icon. Adaptive release builds still require a matching catalog.
After changing the artwork, regenerate the catalog with full Xcode 26 or newer
(Command Line Tools alone do not include `actool`):

```sh
bash packaging/compile-icon.sh
```

The adaptive build compiles the source whenever full Xcode 26+ is available.
The adaptive app uses the catalog alone. Its packaging job checks the bundle and saves `Assets.car`
and `catalog.json` in the `preview-pro-max-icon-catalog-adaptive` artifact.
The legacy job builds and checks the flattened `.icns` icon.

# Desktop app icon

`PreviewProMax.icon` is the editable Icon Composer project. The original artwork
uses a document, a blue mountain photograph, and a magnifier to echo the visual
language of Preview on macOS 15. It does not contain Apple's artwork.

On macOS 26 and later, the app uses the layered project compiled into `Assets.car`.
The icon has Default and Dark appearances. Icon Composer also derives the
clear and tinted appearances from these layers. Windows and macOS 15
use the neutral flattened `icon.ico` and `icon.icns` respectively. These remain
legible against light and dark desktops. Legacy icon formats do not provide
the system appearance switching of the layered macOS icon.

Edit the layered artwork in `PreviewProMax.icon` with Apple's Icon Composer.
The flattened source for other desktops is `icon.svg`. From the repository
root, regenerate the PNG and Windows ICO files with
`cargo xtask icons`. On macOS this also
builds the legacy ICNS with `iconutil`.

The checked-in catalog lets macOS builds use the adaptive icon with Command Line
Tools alone. The build verifies its source and catalog hashes before using it.
After changing the artwork, regenerate the catalog with full Xcode 26 or newer
(Command Line Tools alone do not include `actool`):

```sh
bash packaging/compile-icon.sh
```

The adaptive build compiles the source whenever full Xcode 26+ is available.
The adaptive app uses the catalog alone. Its packaging job checks the bundle and saves `Assets.car`
and `catalog.json` in the `preview-pro-max-icon-catalog-adaptive` artifact.
The legacy job builds and checks the flattened `.icns` icon.

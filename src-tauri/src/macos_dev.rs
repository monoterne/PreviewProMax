use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSDictionary, NSMutableCopying, NSObject, NSProcessInfo, NSString, NSURL};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::{env, fs, io, process};
use tauri::{Context, Wry};

fn install_file(source: &Path, destination: &Path) -> io::Result<()> {
    let staging = destination.with_extension(process::id().to_string());
    fs::copy(source, &staging)?;
    fs::rename(staging, destination)
}

pub fn launch_in_bundle(context: &Context<Wry>) -> io::Result<()> {
    let executable = env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| io::Error::other("Missing executable directory"))?;
    if directory.ends_with("Contents/MacOS") {
        return Ok(());
    }

    let config = context.config();
    let package = context.package_info();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = config
        .bundle
        .icon
        .iter()
        .find(|icon| icon.ends_with("/Assets.car"));
    let catalog = catalog.filter(|_| {
        NSProcessInfo::processInfo()
            .operatingSystemVersion()
            .majorVersion
            >= 26
    });
    let flavor = if catalog.is_some() {
        "adaptive"
    } else {
        "legacy"
    };
    let bundle = directory
        .join("dev-bundle")
        .join(&config.identifier)
        .join(flavor)
        .join(format!("{}.app", package.name));
    let contents = bundle.join("Contents");
    let resources = contents.join("Resources");
    let binaries = contents.join("MacOS");
    fs::create_dir_all(&resources)?;
    fs::create_dir_all(&binaries)?;

    let binary_name = executable
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("Missing executable name"))?;
    let binary = binaries.join(binary_name);
    install_file(&executable, &binary)?;
    install_file(
        &source.join("icons/icon.icns"),
        &resources.join("icon.icns"),
    )?;

    let base = NSURL::from_file_path(source.join("Info.plist")).expect("Info.plist URL");
    let plist =
        unsafe { NSDictionary::<NSString, NSObject>::dictionaryWithContentsOfURL_error(&base) }
            .map_err(|error| io::Error::other(error.to_string()))?
            .mutableCopy();
    let version = package.version.to_string();
    for (key, value) in [
        ("CFBundleName", package.name.as_str()),
        ("CFBundleDisplayName", package.name.as_str()),
        ("CFBundleIdentifier", config.identifier.as_str()),
        ("CFBundleExecutable", binary_name),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", version.as_str()),
        ("CFBundleVersion", version.as_str()),
        ("CFBundleIconFile", "icon.icns"),
    ] {
        plist.insert(&*NSString::from_str(key), &NSString::from_str(value));
    }
    if let Some(catalog) = catalog {
        install_file(&source.join(catalog), &resources.join("Assets.car"))?;
        plist.insert(
            &*NSString::from_str("CFBundleIconName"),
            &NSString::from_str("PreviewProMax"),
        );
    }
    let destination =
        NSURL::from_file_path(contents.join("Info.plist")).expect("Bundle Info.plist URL");
    unsafe { plist.writeToURL_error(&destination) }
        .map_err(|error| io::Error::other(error.to_string()))?;

    let signed = process::Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(&bundle)
        .output()?;
    if !signed.status.success() {
        return Err(io::Error::other(String::from_utf8_lossy(&signed.stderr)));
    }

    // Keep the process ID Tauri watches when it restarts the app.
    Err(process::Command::new(binary)
        .args(env::args_os().skip(1))
        .exec())
}

pub fn restore_bundle_icon() {
    let application =
        NSApplication::sharedApplication(MainThreadMarker::new().expect("AppKit main thread"));
    // Tauri installs a flat dev icon before Ready. AppKit restores the bundle icon on nil.
    unsafe { application.setApplicationIconImage(None) };
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        // The Windows 11 package dependency APIs are only needed by Reactor.
        // Older Windows installations must still be able to start GPUI.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:api-ms-win-appmodel-runtime-l1-1-5.dll");
            println!("cargo:rustc-link-arg-bins=delayimp.lib");
        }
        println!("cargo:rerun-if-changed=packaging/icons/icon.ico");
        // GPUI supplies the process manifest and loads icon resource 1.
        let mut resources = winresource::WindowsResource::new();
        resources
            .set_icon("packaging/icons/icon.ico")
            .set("ProductName", "Preview Pro Max")
            .set("FileDescription", "Preview Pro Max")
            .set("OriginalFilename", "preview-pro-max.exe");
        // Keep notices with the portable executable even when copied alone.
        for (index, file) in ["LICENSE", "NOTICE", "LICENSE-APACHE", "LICENSE-BSD"]
            .iter()
            .enumerate()
        {
            println!("cargo:rerun-if-changed={file}");
            resources.append_rc_content(&format!("{} RCDATA \"{file}\"", index + 1));
        }
        println!("cargo:rerun-if-env-changed=PPM_NOTICES");
        if let Ok(notices) = std::env::var("PPM_NOTICES") {
            println!("cargo:rerun-if-changed={notices}");
            resources.append_rc_content(&format!("5 RCDATA \"{}\"", notices.replace('\\', "/")));
        }
        resources.compile().expect("Windows application resources");
    }
}

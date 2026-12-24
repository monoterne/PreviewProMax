fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        // only reactor needs windows 11 package apis, so let gpui start on older systems
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:api-ms-win-appmodel-runtime-l1-1-5.dll");
            println!("cargo:rustc-link-arg-bins=delayimp.lib");
        }
        println!("cargo:rerun-if-changed=packaging/icons/icon.ico");
        println!("cargo:rerun-if-changed=packaging/icons/pdf.ico");
        // gpui supplies the process manifest and loads icon resource 1
        let mut resources = winresource::WindowsResource::new();
        resources
            .set_icon("packaging/icons/icon.ico")
            .set_icon_with_id("packaging/icons/pdf.ico", "2")
            .set("ProductName", "Preview Pro Max")
            .set("FileDescription", "Preview Pro Max")
            .set("OriginalFilename", "preview-pro-max.exe");
        // embed notices so they travel with the executable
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

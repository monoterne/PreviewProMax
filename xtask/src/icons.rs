//! regenerate desktop icons from the checked-in artwork
use anyhow::Result;
use image::ExtendedColorType::Rgba8;
use image::codecs::ico::{IcoEncoder, IcoFrame};
use resvg::{tiny_skia, usvg};
use std::{fs, path::Path};

fn render_png(tree: &usvg::Tree, size: u32) -> Result<Vec<u8>> {
    let scale = size as f32 / tree.size().width();
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    let mut pixels = tiny_skia::Pixmap::new(size, size).unwrap();
    resvg::render(tree, transform, &mut pixels.as_mut());
    Ok(pixels.encode_png()?)
}

fn write_ico(path: &Path, sizes: &[u32], render: impl Fn(u32) -> Result<Vec<u8>>) -> Result<()> {
    let mut frames = Vec::new();
    for &size in sizes {
        frames.push(IcoFrame::with_encoded(render(size)?, size, size, Rgba8)?);
    }
    IcoEncoder::new(fs::File::create(path)?).encode_images(&frames)?;
    Ok(())
}

pub fn generate(icons: &Path) -> Result<()> {
    let parse = |svg: &[u8]| usvg::Tree::from_data(svg, &usvg::Options::default());
    let app = parse(include_bytes!("../../packaging/icons/icon.svg"))?;
    let render = |size| render_png(&app, size);
    fs::write(icons.join("32x32.png"), render(32)?)?;
    fs::write(icons.join("128x128.png"), render(128)?)?;
    fs::write(icons.join("128x128@2x.png"), render(256)?)?;
    write_ico(&icons.join("icon.ico"), &[16, 24, 32, 48, 64, 256], render)?;

    let pdf = parse(include_bytes!("../../packaging/icons/pdf.svg"))?;
    let small = parse(include_bytes!("../../packaging/icons/pdf-small.svg"))?;
    write_ico(
        &icons.join("pdf.ico"),
        &[16, 20, 24, 32, 40, 48, 64, 96, 128, 256],
        |size| render_png(if size < 32 { &small } else { &pdf }, size),
    )?;

    #[cfg(target_os = "macos")]
    {
        let dir = tempfile::tempdir()?;
        let set = dir.path().join("icon.iconset");
        fs::create_dir(&set)?;
        for size in [16, 32, 128, 256, 512] {
            fs::write(set.join(format!("icon_{size}x{size}.png")), render(size)?)?;
            fs::write(
                set.join(format!("icon_{size}x{size}@2x.png")),
                render(size * 2)?,
            )?;
        }
        let status = std::process::Command::new("iconutil")
            .args(["-c", "icns", "-o"])
            .arg(icons.join("icon.icns"))
            .arg(set)
            .status()?;
        anyhow::ensure!(status.success(), "iconutil failed");
    }
    Ok(())
}

#[test]
fn desktop_icons() -> Result<()> {
    let temp = tempfile::tempdir()?;
    generate(temp.path())?;
    for (name, size) in [
        ("32x32.png", 32),
        ("128x128.png", 128),
        ("128x128@2x.png", 256),
        ("icon.ico", 256),
        ("pdf.ico", 256),
    ] {
        let icon = image::open(temp.path().join(name))?.to_rgba8();
        assert_eq!(icon.dimensions(), (size, size));
        assert_eq!(icon[(0, 0)][3], 0);
        assert_eq!(icon[(size / 2, size / 2)][3], 255);
    }
    #[cfg(target_os = "macos")]
    assert!(fs::read(temp.path().join("icon.icns"))?.starts_with(b"icns"));
    Ok(())
}

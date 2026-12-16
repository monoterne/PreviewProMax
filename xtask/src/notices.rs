use crate::{APP, Metadata, output};
use anyhow::{Context, Result};
use flate2::{Compression, write::GzEncoder};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const SAVED: &str = "packaging/mupdf-notices.txt";

#[derive(Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    manifest_path: PathBuf,
    license: Option<String>,
    authors: Vec<String>,
    repository: Option<String>,
}

// cargo vendor follows mupdf-sys's include list, which omits these upstream
// notices. Save a copy beside the packaging scripts in the source tarball.
pub fn native(packages: &[Package]) -> Result<String> {
    let mupdf = packages
        .iter()
        .find(|p| p.name == "mupdf-sys")
        .context("Missing mupdf-sys")?;
    let root = mupdf.manifest_path.with_file_name("mupdf");
    let mut texts = Vec::new();
    for path in [
        "resources/fonts/urw/OFL.txt",
        "thirdparty/freetype/docs/FTL.TXT",
        "thirdparty/harfbuzz/COPYING",
        "thirdparty/jbig2dec/LICENSE",
        "thirdparty/lcms2/LICENSE",
        "thirdparty/libjpeg/README",
        "thirdparty/openjpeg/LICENSE",
        "thirdparty/zlib/LICENSE",
    ] {
        let contents =
            fs::read_to_string(root.join(path)).with_context(|| format!("Reading {path}"))?;
        texts.push(format!("MuPDF / {path}\n\n{contents}"));
    }
    Ok(texts.join("\n\n"))
}

fn is_notice(file: &str) -> bool {
    let file = file.to_ascii_lowercase();
    [
        "license",
        "licence",
        "copying",
        "unlicense",
        "unlicence",
        "notice",
        "copyright",
    ]
    .iter()
    .any(|prefix| file.starts_with(prefix))
}

pub fn write(path: &Path, meta: &Metadata) -> Result<()> {
    // Restrict the index to the viewer's normal dependencies. The workspace
    // also includes tests, packaging tools and build-time proc macros.
    let tree = output(Command::new("cargo").args([
        "tree",
        "--locked",
        "--color=never",
        "-p",
        APP,
        "--edges",
        "normal,no-proc-macro",
        "--prefix",
        "none",
    ]))?;
    let linked: HashSet<_> = tree
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?, words.next()?.strip_prefix('v')?))
        })
        .collect();
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut index = vec!["Preview Pro Max third-party notices".into(), String::new()];
    for pkg in &meta.packages {
        if pkg.name == APP || !linked.contains(&(pkg.name.as_str(), pkg.version.as_str())) {
            continue;
        }
        let label = format!("{} {}", pkg.name, pkg.version);
        let license = pkg.license.as_deref().unwrap_or("see license text");
        let repository = pkg.repository.as_deref().unwrap_or_default();
        index.push(format!("{label}  {license}  {repository}"));
        index.extend_from_slice(&pkg.authors);
        for entry in fs::read_dir(
            pkg.manifest_path
                .parent()
                .context("Missing crate directory")?,
        )? {
            let entry = entry?;
            let file = entry.file_name().to_string_lossy().into_owned();
            if !is_notice(&file) || !entry.file_type()?.is_file() {
                continue;
            }
            let text = fs::read_to_string(entry.path())
                .with_context(|| format!("Reading {label} / {file}"))?;
            let text = text.trim().replace("\r\n", "\n");
            if !text.is_empty() {
                texts
                    .entry(text)
                    .or_default()
                    .push(format!("{label} / {file}"));
            }
        }
    }
    for (text, mut sources) in texts {
        sources.sort();
        index.push(format!("\n{}\n\n{text}", sources.join("\n")));
    }
    index.push("\nEmbedded CFF fixture / FoxitSerif".into());
    index.push(fs::read_to_string(
        meta.workspace_root
            .join("tests/fixtures/native/LICENSE_FOXIT"),
    )?);
    index.push(String::new());
    let saved = meta.workspace_root.join(SAVED);
    index.push(if saved.try_exists()? {
        fs::read_to_string(saved)?
    } else {
        native(&meta.packages)?
    });
    let mut gzip = GzEncoder::new(fs::File::create(path)?, Compression::best());
    gzip.write_all(index.join("\n").as_bytes())?;
    gzip.finish()?;
    Ok(())
}

#[test]
fn notices_cover_the_viewer_and_embedded_assets() -> Result<()> {
    use std::io::Read;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("THIRD-PARTY.txt.gz");
    write(&file, &crate::metadata()?)?;
    let mut text = String::new();
    flate2::read::GzDecoder::new(fs::File::open(file)?).read_to_string(&mut text)?;
    assert!(text.contains("\ngpui ") && text.contains("\nmupdf-sys "));
    assert!(!text.contains("\nxtask "));
    assert!(text.contains("Embedded CFF fixture / FoxitSerif"));
    assert_eq!(text.matches("MuPDF / ").count(), 8);
    Ok(())
}

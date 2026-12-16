use anyhow::{Result, ensure};
use md5::{Digest as _, Md5};
use mupdf::{
    DestinationKind, Page, Rect,
    link::LinkDestination,
    pdf::{PdfDocument, PdfObject},
};
use sha2::{Digest as _, Sha256};
use std::{fmt::Write, fs::File, io::Read, path::Path};
use url::Url;

#[derive(Clone, Debug)]
pub struct Info {
    /// The original PDF trailer ID, or the SHA-256 of the entire file.
    pub fingerprint: String,
    /// PDF.js' prefix hash is useful for finding old saves, never for new edits.
    pub legacy_fingerprint: Option<String>,
    /// MuPDF page space includes the document's own /Rotate and CropBox.
    pub pages: Vec<[f32; 2]>,
    pub outline: Vec<Outline>,
    pub outline_error: bool,
}

#[derive(Clone, Debug)]
pub struct Outline {
    pub title: String,
    pub page: Option<usize>,
    pub position: Option<[f32; 2]>,
    pub children: Vec<Outline>,
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Page(usize),
    Url(String),
}

#[derive(Clone, Debug)]
pub struct Link {
    pub rect: [f32; 4],
    pub target: Target,
    pub position: Option<[f32; 2]>,
}

fn entry(object: &PdfObject, key: &str) -> Option<PdfObject> {
    object.get_dict(key).ok().flatten()
}

fn hex(bytes: &[u8]) -> String {
    let mut value = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(value, "{byte:02x}").unwrap();
    }
    value
}

fn fingerprint(
    document: &PdfDocument,
    path: &Path,
    closed: impl Fn() -> bool,
) -> Result<(String, Option<String>)> {
    let id = entry(&document.trailer()?, "ID")
        .and_then(|ids| ids.get_array(0).ok()?)
        .and_then(|id| id.as_bytes().ok())
        .filter(|id| id.len() == 16 && id.iter().any(|b| *b != 0));
    if let Some(id) = id {
        return Ok((hex(&id), None));
    }
    let (digest, legacy) = file_fingerprints(File::open(path)?, closed)?;
    Ok((digest, Some(legacy)))
}

fn file_fingerprints(mut file: impl Read, closed: impl Fn() -> bool) -> Result<(String, String)> {
    // Hash the original bytes before adding the padding PDF.js used for short files.
    let mut prefix = Vec::with_capacity(1024);
    file.by_ref().take(1024).read_to_end(&mut prefix)?;
    let mut digest = Sha256::new();
    digest.update(&prefix);
    prefix.resize(1024, 0);
    let mut chunk = [0; 64 * 1024];
    loop {
        ensure!(!closed(), "Viewer closed");
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => digest.update(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok((
        format!("sha256:{}", hex(&digest.finalize())),
        hex(&Md5::digest(prefix)),
    ))
}

pub(super) fn info(document: &PdfDocument, path: &Path, closed: impl Fn() -> bool) -> Result<Info> {
    let count = document.page_count()?;
    ensure!(count > 0, "Empty document");
    let (fingerprint, legacy_fingerprint) = fingerprint(document, path, &closed)?;
    let mut pages = Vec::new();
    for index in 0..count {
        ensure!(!closed(), "Viewer closed");
        let bounds = document.load_page(index)?.bounds()?;
        let size = [bounds.width(), bounds.height()];
        ensure!(
            size.iter().all(|n| n.is_finite() && *n > 0.),
            "Invalid page dimensions"
        );
        pages.push(size);
    }
    let root = document
        .catalog()
        .ok()
        .and_then(|catalog| entry(&catalog, "Outlines"));
    let (outline, outline_error) = match document.outlines() {
        Ok(items) => (outlines(items, root, &pages), false),
        Err(error) => {
            eprintln!("Failed to read PDF outline: {error}");
            (Vec::new(), true)
        }
    };
    Ok(Info {
        fingerprint,
        legacy_fingerprint,
        pages,
        outline,
        outline_error,
    })
}

fn outlines(
    items: Vec<mupdf::Outline>,
    parent: Option<PdfObject>,
    pages: &[[f32; 2]],
) -> Vec<Outline> {
    // MuPDF resolves the title, URI and named destinations. Its safe Outline
    // wrapper omits the expanded state, which is the sign of the PDF Count.
    let mut current = parent.and_then(|root| entry(&root, "First"));
    items
        .into_iter()
        .map(|item| {
            let open = current
                .as_ref()
                .and_then(|obj| entry(obj, "Count"))
                .and_then(|n| n.as_int().ok())
                .unwrap_or_default()
                >= 0;
            let next = current.as_ref().and_then(|obj| entry(obj, "Next"));
            let (page, position) = item
                .dest
                .and_then(|dest| destination(dest, pages))
                .map_or((None, None), |(page, point)| (Some(page), point));
            let children = outlines(item.down, current.take(), pages);
            current = next;
            Outline {
                title: item.title,
                page,
                position,
                children,
                open,
            }
        })
        .collect()
}

fn destination(dest: LinkDestination, pages: &[[f32; 2]]) -> Option<(usize, Option<[f32; 2]>)> {
    use DestinationKind::*;
    let page = dest.loc.page_number as usize;
    let [width, height] = *pages.get(page)?;
    let (x, y) = match dest.kind {
        Fit | FitB => (None, None),
        FitH { top } | FitBH { top } => (None, top),
        FitV { left } | FitBV { left } => (left, None),
        XYZ { left, top, .. } => (left, top),
        // In Fitz coordinates y increases downward.
        FitR {
            left, bottom, top, ..
        } => (Some(left), Some(bottom.min(top))),
    };
    let position = (x.is_some() || y.is_some()).then(|| {
        [
            (x.unwrap_or_default() / width).clamp(0., 1.),
            (y.unwrap_or_default() / height).clamp(0., 1.),
        ]
    });
    Some((page + 1, position))
}

pub(super) fn external(uri: &str) -> Option<String> {
    // Only the absolute URL schemes recognized by the previous viewer.
    let url = Url::parse(uri).ok()?;
    matches!(url.scheme(), "http" | "https" | "ftp" | "mailto" | "tel").then(|| url.into())
}

pub(super) fn links(page: &Page, bounds: Rect, pages: &[[f32; 2]]) -> Result<Vec<Link>> {
    Ok(page
        .links()?
        .filter_map(|link| {
            let rect = normalized(link.bounds, bounds);
            if rect[0] >= rect[2] || rect[1] >= rect[3] {
                return None;
            }
            let (target, position) = if let Some(dest) = link.dest {
                let (page, position) = destination(dest, pages)?;
                (Target::Page(page), position)
            } else {
                (Target::Url(external(&link.uri)?), None)
            };
            Some(Link {
                rect,
                target,
                position,
            })
        })
        .collect())
}

pub(super) fn normalized(rect: Rect, page: Rect) -> [f32; 4] {
    [
        (rect.x0 - page.x0) / page.width(),
        (rect.y0 - page.y0) / page.height(),
        (rect.x1 - page.x0) / page.width(),
        (rect.y1 - page.y0) / page.height(),
    ]
    .map(|v| if v.is_finite() { v.clamp(0., 1.) } else { 0. })
}

#[test]
fn fallback_hashes_the_last_byte_even_for_short_or_multichunk_files() {
    for size in [123, 200_000] {
        let mut bytes = vec![1; size];
        let (key, legacy) = file_fingerprints(&bytes[..], || false).unwrap();
        bytes.push(0);
        let (longer, padded) = file_fingerprints(&bytes[..], || false).unwrap();
        assert_eq!(legacy, padded);
        assert_ne!(key, longer);
    }
}

#[test]
fn closing_the_viewer_stops_hashing_between_chunks() {
    let mut source = std::io::repeat(0).take(1024 * 1024);
    let closed = std::cell::Cell::new(false);
    let error = file_fingerprints(&mut source, || closed.replace(true)).unwrap_err();
    assert_eq!(error.to_string(), "Viewer closed");
    assert!(source.limit() > 0 && source.limit() < 1024 * 1024);
}

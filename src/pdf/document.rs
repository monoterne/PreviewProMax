use anyhow::{Result, ensure};
use md5::{Digest, Md5};
use mupdf::{
    DestinationKind, Page, Rect,
    link::LinkDestination,
    pdf::{PdfDocument, PdfObject},
};
use std::{fs::File, io::Read, path::Path};
use url::Url;

#[derive(Clone, Debug)]
pub struct Info {
    /// Original PDF.js fingerprint, without the storage prefix.
    pub fingerprint: String,
    /// MuPDF page space includes the document's own /Rotate and CropBox.
    pub pages: Vec<[f32; 2]>,
    pub outline: Vec<Outline>,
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

fn fingerprint(document: &PdfDocument, path: &Path) -> Result<String> {
    // Match PDF.js' original identifier, including the zero padding it uses
    // when the fallback MD5 input is shorter than 1024 bytes.
    let id = entry(&document.trailer()?, "ID")
        .and_then(|ids| ids.get_array(0).ok()?)
        .and_then(|id| id.as_bytes().ok())
        .filter(|id| id.len() == 16 && id.iter().any(|b| *b != 0));
    if let Some(id) = id {
        return Ok(id.iter().map(|b| format!("{b:02x}")).collect());
    }
    let mut prefix = Vec::with_capacity(1024);
    File::open(path)?.take(1024).read_to_end(&mut prefix)?;
    prefix.resize(1024, 0);
    Ok(format!("{:x}", Md5::digest(prefix)))
}

pub(super) fn info(document: &PdfDocument, path: &Path, closed: impl Fn() -> bool) -> Result<Info> {
    let count = document.page_count()?;
    ensure!(count > 0, "Empty document");
    let fingerprint = fingerprint(document, path)?;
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
    let outline = outlines(document.outlines().unwrap_or_default(), root, &pages);
    Ok(Info {
        fingerprint,
        pages,
        outline,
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

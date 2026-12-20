use super::*;
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native/viewer.pdf")
}

fn key(page: usize) -> RenderKey {
    RenderKey {
        page,
        width: 500,
        rotation: 0,
        invert_images: false,
        thumbnail: false,
    }
}

fn next(events: &Receiver<Event>) -> Event {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match events.try_recv() {
            Ok(event) => return event,
            Err(async_channel::TryRecvError::Empty) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1))
            }
            Err(error) => panic!("Missing worker response: {error}"),
        }
    }
}

fn opened(events: &Receiver<Event>) -> Info {
    match next(events) {
        Event::Opened(info) => info,
        other => panic!("Expected open, got {other:?}"),
    }
}

fn open_sample(pdf: String) -> (tempfile::TempDir, Engine, Receiver<Event>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.pdf");
    std::fs::write(&path, pdf).unwrap();
    let (engine, events) = Engine::open(path);
    opened(&events);
    (dir, engine, events)
}

#[track_caller]
fn search(engine: &Engine, events: &Receiver<Event>, id: u64, query: &str) -> Vec<Hit> {
    engine.find(id, query.into());
    match next(events) {
        Event::Found(actual, hits) if actual == id => hits,
        other => panic!("Expected results for {query:?} (id {id}), got {other:?}"),
    }
}

#[track_caller]
fn assert_match(
    text: &PageText,
    hits: &[Hit],
    query: &str,
    expected: std::ops::Range<usize>,
    original: &str,
) {
    assert_eq!(hits.len(), 1, "{query}");
    let hit = &hits[0];
    assert_eq!(hit.range, expected, "{query}");
    assert_eq!(hit.rects, text.rects(expected), "{query}");
    assert_eq!(text.copy(hit.range.clone()), original, "{query}");
    assert_eq!(
        &hit.snippet[hit.matched.clone()],
        original.replace('\n', " "),
        "{query}"
    );
}

fn render(engine: &Engine, events: &Receiver<Event>, key: RenderKey) -> Raster {
    engine.request(vec![key]);
    match next(events) {
        Event::Rendered(raster) => {
            assert_eq!(raster.key, key);
            assert_eq!(
                raster.light.len(),
                (raster.width * raster.height * 4) as usize
            );
            if let Some(dark) = &raster.dark {
                assert_eq!(dark.len(), raster.light.len());
            }
            raster
        }
        other => panic!("Expected rendered page, got {other:?}"),
    }
}

#[test]
fn tide_atlas_vector_waves_remain_colored_on_both_papers() {
    let (engine, events) = Engine::open(fixture().with_file_name("tide-atlas.pdf"));
    let info = opened(&events);
    assert_eq!(info.pages, [[612., 460.]; 4]);
    for page in 1..=4 {
        let raster = render(&engine, &events, key(page));
        // The middle third contains the wave paths, clear of titles and rules.
        for dark in [false, true] {
            let mut colored = 0;
            for y in raster.height / 3..2 * raster.height / 3 {
                for x in (0..raster.width).step_by(4) {
                    let [b, g, r] = displayed(&raster, x, y, dark);
                    if b.max(g).max(r) - b.min(g).min(r) > 30 {
                        colored += 1;
                    }
                }
            }
            assert!(colored > 500, "page {page}, dark={dark}, colored={colored}");
        }
    }
}

#[test]
fn reference_fixture() {
    let (engine, events) = Engine::open(fixture());
    let info = opened(&events);
    engine.legacy_pages([1]);
    assert_eq!(info.pages.len(), 24);
    assert_eq!(&info.pages[..2], &[[612., 792.], [500., 792.]]);
    assert_eq!(
        info.fingerprint,
        "sha256:ede7c6920d14afdb83bf173206c242db7c896676444756934692e95b200cd0bc"
    );
    assert_eq!(
        info.legacy_fingerprint.as_deref(),
        Some("08efceef948e5f1b6351aa1bdc83d71d")
    );
    let chapter = &info.outline[0];
    assert_eq!(chapter.title, "Chapter one");
    assert_eq!(chapter.page, Some(5));
    assert!(chapter.open);
    let section = &chapter.children[0];
    assert_eq!(section.page, Some(12));
    let position = section.position.unwrap();
    assert!((position[0] - 32. / 500.).abs() < 0.001);
    assert!((position[1] - 652. / 792.).abs() < 0.001);
    let raster = render(&engine, &events, key(1));
    assert_eq!(raster.links.len(), 2);
    assert!(
        raster
            .links
            .iter()
            .any(|link| link.target == Target::Page(12) && link.position == Some(position))
    );
    assert!(
        raster
            .links
            .iter()
            .any(|link| link.target == Target::Url("https://example.org/".into()))
    );
    let text = raster.text.unwrap();
    assert_eq!(
        text.copy(0..text.glyphs.len()),
        "Page 1\nalpha target\nbeta target\nsplit\ntarget\ninter-\nnational"
    );
    let range = text.legacy_range(1, 6, 2, 4).unwrap();
    assert_eq!(text.copy(range.clone()), "target\nbeta");
    assert_eq!(text.rects(range.clone()).len(), 2);
    let [x0, y0, x1, y1] = text.glyphs[range.start].rect;
    assert_eq!(
        text.nearest([(x0 + x1) / 2., (y0 + y1) / 2.]),
        Some(range.start)
    );
}

#[test]
fn search_preserves_occurrences_and_line_breaks() {
    let (engine, events) = Engine::open(fixture());
    opened(&events);
    let hits = search(&engine, &events, 1, "TÁRGET");
    assert_eq!(hits.len(), 72);
    for (index, hit) in hits.iter().enumerate() {
        assert_eq!(hit.page, index / 3 + 1);
        assert_eq!(hit.occurrence, index % 3 + 1);
        assert_eq!(&hit.snippet[hit.matched.clone()], "target");
        assert_eq!(hit.rects.len(), 1);
    }
    for (query, expected) in [
        ("split   target", "split target"),
        ("international", "inter- national"),
    ] {
        let hits = search(&engine, &events, 2, query);
        assert_eq!(hits.len(), 24);
        assert_eq!(&hits[0].snippet[hits[0].matched.clone()], expected);
        assert_eq!(hits[0].rects.len(), 2);
    }
    let rotated = render(
        &engine,
        &events,
        RenderKey {
            rotation: 90,
            ..key(1)
        },
    );
    let text = rotated.text.unwrap();
    assert_eq!(text.rects(hits[0].range.clone()), hits[0].rects);
    assert!(search(&engine, &events, 3, "no-such-word").is_empty());
}

#[test]
fn search_respects_compound_hyphens_and_ignores_accents() {
    let stream = r"BT /F3 20 Tf 40 700 Td (non-) Tj 0 -35 Td (English) Tj
        0 -35 Td (inter-) Tj 0 -35 Td (national) Tj
        0 -35 Td (fran\347ais re\347u) Tj
        0 -35 Td (UP-) Tj 0 -35 Td (PER) Tj ET";
    let (_dir, engine, events) = open_sample(sample_text_pdf(stream));
    let text = render(&engine, &events, key(1)).text.unwrap();
    for (query, expected, original) in [
        ("non-English", 0..11, "non-\nEnglish"),
        ("international", 11..25, "inter-\nnational"),
        ("francais", 25..33, "français"),
        ("français", 25..33, "français"),
        ("recu", 34..38, "reçu"),
        ("rec\u{327}u", 34..38, "reçu"),
        ("upper", 38..44, "UP-\nPER"),
    ] {
        let hits = search(&engine, &events, 1, query);
        assert_match(&text, &hits, query, expected, original);
    }
    for query in ["nonEnglish", "inter-national", "up-per"] {
        assert!(search(&engine, &events, 1, query).is_empty(), "{query}");
    }
}

#[test]
fn search_keeps_pdfjs_significant_marks() {
    for mark in ["\u{3099}", "\u{309a}", "\u{94d}", "\u{1b44}", "\u{f74}"] {
        assert!(Search::new(1, mark).is_some(), "{mark:?}");
    }
    for mark in ["\u{327}", "\u{301}", "\u{20dd}", "\u{903}"] {
        assert!(Search::new(1, mark).is_none(), "{mark:?}");
    }
}

#[test]
fn search_optional_spaces_keep_original_glyphs_and_snippets() {
    let stream = r"BT /F1 20 Tf 40 700 Td (A - B code: 123) Tj
        0 -35 Td (label:) Tj 0 -35 Td (456) Tj
        0 -35 Td (C \320 D) Tj 0 -35 Td (C + +) Tj
        0 -35 Td (X -- Y X - - Y X = Y X-Y) Tj
        0 -35 Td (foo .* bar foo bar) Tj 0 -35 Td (aaa : z) Tj
        0 -35 Td (! a ! ! a! ID : 8 id:8) Tj ET";
    let (_dir, engine, events) = open_sample(sample_text_pdf(stream));
    let text = render(&engine, &events, key(1)).text.unwrap();
    // Checked against the PDF.js 6.5.438 find controller, including queries
    // beginning and ending with punctuation. Line breaks don't count as glyphs.
    for (query, expected, original) in [
        ("A-B", 0..5, "A - B"),
        ("A - B", 0..5, "A - B"),
        ("A-", 0..3, "A -"),
        ("-B", 2..5, "- B"),
        ("code:123", 6..15, "code: 123"),
        ("code: 123", 6..15, "code: 123"),
        (":123", 10..15, ": 123"),
        ("code:", 6..11, "code:"),
        ("label:456", 15..24, "label:\n456"),
        ("C—D", 24..29, "C — D"),
        ("C++", 29..34, "C + +"),
    ] {
        let hits = search(&engine, &events, 1, query);
        assert_match(&text, &hits, query, expected, original);
    }

    for (query, expected) in [
        ("X--Y", "X -- Y"),
        ("foo.*bar", "foo .* bar"),
        ("aa:z", "aa : z"),
        ("!a!", "! a!"),
    ] {
        let hits = search(&engine, &events, 1, query);
        assert_eq!(hits.len(), 1, "{query}");
        assert_eq!(text.copy(hits[0].range.clone()), expected);
    }
    let hits = search(&engine, &events, 1, "id:8");
    assert_eq!(hits.len(), 2);
    for (index, original) in ["ID : 8", "id:8"].iter().enumerate() {
        assert_eq!(hits[index].occurrence, index + 1);
        assert_eq!(text.copy(hits[index].range.clone()), *original);
    }
    // Explicit spaces are required. Equals is a symbol, not punctuation.
    for query in ["X - Y", "X=Y", "foo.bar", &"C+".repeat(50_000)] {
        assert!(search(&engine, &events, 1, query).is_empty(), "{query}");
    }
}

#[test]
fn dark_pages_and_thumbnails_keep_image_colors_at_all_rotations() {
    let (engine, events) = Engine::open(fixture());
    opened(&events);
    for (rotation, thumbnail) in [(0, false), (90, false), (180, true), (270, true)] {
        let mut key = RenderKey {
            rotation,
            thumbnail,
            ..key(2)
        };
        let draw = |request| {
            let raster = render(&engine, &events, request);
            assert_eq!(raster.text.is_none(), thumbnail);
            assert_eq!(raster.height, if rotation % 180 == 0 { 792 } else { 316 });
            let middle = ((raster.height / 2 * raster.width + raster.width / 2) * 4) as usize;
            assert_eq!(raster.light[..4], if thumbnail { [255; 4] } else { [0; 4] });
            assert_eq!(raster.light[middle..middle + 4], [0, 0, 255, 255]);
            let dark = raster.dark.unwrap();
            assert_eq!(
                dark[..4],
                if thumbnail {
                    [40, 36, 35, 255]
                } else {
                    [255, 255, 255, 0]
                }
            );
            dark[middle..middle + 4].to_vec()
        };
        let red = [0, 0, 255, 255];
        assert_eq!(draw(key), red);
        key.invert_images = true;
        assert_ne!(draw(key), red);
    }
}

#[test]
fn dark_pages_and_thumbnails_preserve_only_visible_parts_of_cropped_images() {
    let red = "BI /W 1 /H 1 /BPC 8 /CS /RGB /F /AHx ID ff0000> EI";
    // Clip a full-page photo to the left half, cut a hole with the even-odd
    // rule, then restore both clips before painting a second photo at top right.
    let stream = format!(
        "q 0 0 306 792 re W n q 0 0 612 792 re 76 198 154 396 re W* n
         612 0 0 792 0 0 cm {red} Q Q
         q 153 0 0 198 459 594 cm {red} Q"
    );
    check_image_colors(
        sample_text_pdf(&stream),
        &[(1, 8, true), (4, 8, false), (14, 8, false), (14, 2, true)],
    );
}

#[test]
fn dark_pages_and_thumbnails_preserve_repeated_image_tiles() {
    // Each tile has a red photo in its bottom-left quarter and blank paper elsewhere.
    let photo = "q 76.5 0 0 99 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /RGB /F /AHx ID ff0000> EI Q";
    let pattern = format!(
        "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1
         /BBox [0 0 76.5 99] /XStep 153 /YStep 198 /Resources << >> /Length {} >>
         stream\n{photo}\nendstream",
        photo.len()
    );
    let stream = "/Pattern cs /Im scn 0 0 612 792 re f";
    check_image_colors(
        sample_pdf(stream, 0, Some(("Pattern", &[&pattern]))),
        &[(1, 15, true), (5, 15, true), (5, 11, true), (7, 11, false)],
    );
}

// Composite the raster as GPUI does, including pages that share one texture.
fn displayed(raster: &Raster, x: u32, y: u32, dark: bool) -> [u8; 3] {
    let (pixels, paper) = if dark {
        (raster.dark.as_ref().unwrap_or(&raster.light), [40, 36, 35])
    } else {
        (&raster.light, [255; 3])
    };
    let i = (y * raster.width + x) as usize * 4;
    let alpha = u16::from(pixels[i + 3]);
    std::array::from_fn(|c| {
        ((u16::from(pixels[i + c]) * alpha + paper[c] * (255 - alpha) + 127) / 255) as u8
    })
}

fn translucent_image(underlay: &str) -> String {
    let rgb = "ff0000 ff0000 ff0000 ff0000 ffffff>";
    let alpha = "20 40 80 ff ff>";
    let image = format!(
        "<< /Type /XObject /Subtype /Image /Width 5 /Height 1 /ColorSpace /DeviceRGB
         /BitsPerComponent 8 /SMask 9 0 R /Filter /ASCIIHexDecode /Length {} >>
         stream\n{rgb}\nendstream",
        rgb.len()
    );
    let mask = format!(
        "<< /Type /XObject /Subtype /Image /Width 5 /Height 1 /ColorSpace /DeviceGray
         /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length {} >>
         stream\n{alpha}\nendstream",
        alpha.len()
    );
    sample_pdf(
        &format!("{underlay} q 612 0 0 792 0 0 cm /Im Do Q"),
        0,
        Some(("XObject", &[&image, &mask])),
    )
}

#[test]
fn translucent_images_share_one_surface_and_blend_over_both_papers() {
    let (_dir, engine, events) = open_sample(translucent_image(""));
    for (width, thumbnail) in [(612, false), (128, true)] {
        let raster = render(
            &engine,
            &events,
            RenderKey {
                width,
                thumbnail,
                ..key(1)
            },
        );
        assert!(raster.dark.is_none());
        for (index, coverage) in [32, 64, 128, 255, 255].into_iter().enumerate() {
            let x = width * (index as u32 * 2 + 1) / 10;
            let color = if index == 4 { [255; 3] } else { [0, 0, 255] };
            for (dark, paper) in [(false, [255; 3]), (true, [40, 36, 35])] {
                let shown = displayed(&raster, x, raster.height / 2, dark);
                for channel in 0..3 {
                    let expected =
                        (color[channel] * coverage + paper[channel] * (255 - coverage) + 127) / 255;
                    assert!(
                        (i32::from(shown[channel]) - expected).abs() <= 2,
                        "thumbnail={thumbnail}, dark={dark}, column={index}, channel={channel}: {shown:?} != {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn ink_stays_visible_through_a_translucent_stamp() {
    // At 1600 px the rule lies between two image-only bands. Check that the
    // earlier band is copied when the dark texture is first needed.
    let (_dir, engine, events) = open_sample(translucent_image("0 g 0 380 612 32 re f"));
    for (width, thumbnail) in [(1600, false), (128, true)] {
        let raster = render(
            &engine,
            &events,
            RenderKey {
                width,
                thumbnail,
                ..key(1)
            },
        );
        let mid = raster.height / 2;
        for (dark, expected) in [(false, [0u8, 0, 128]), (true, [127, 127, 255])] {
            let shown = displayed(&raster, width / 2, mid, dark);
            for (got, want) in shown.into_iter().zip(expected) {
                assert!(got.abs_diff(want) <= 2, "{thumbnail} {dark} {shown:?}");
            }
            assert_eq!(
                displayed(&raster, width / 2, mid / 2, dark),
                displayed(&raster, width / 2, mid + mid / 2, dark)
            );
        }
    }
}

#[test]
fn a_luminosity_mask_preserves_the_shape_and_color_of_a_stamp() {
    // The soft mask paints half gray in the center and leaves the rest clear.
    let gray = "0.5 g 153 198 306 396 re f";
    let group = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << >>
         /Group << /S /Transparency /CS /DeviceGray >> /Length {} >>
         stream\n{gray}\nendstream",
        gray.len()
    );
    let state = "<< /Type /ExtGState /SMask << /S /Luminosity /G 9 0 R >> >>";
    let stream = "0 g 0 380 612 32 re f q /Im gs 612 0 0 792 0 0 cm
                  BI /W 1 /H 1 /BPC 8 /CS /RGB /F /AHx ID ff0000> EI Q";
    let (_dir, engine, events) =
        open_sample(sample_pdf(stream, 0, Some(("ExtGState", &[state, &group]))));
    for (width, thumbnail) in [(612, false), (128, true)] {
        let raster = render(
            &engine,
            &events,
            RenderKey {
                width,
                thumbnail,
                ..key(1)
            },
        );
        let y = raster.height / 2;
        assert_eq!(displayed(&raster, width / 8, y, true), [255; 3]);
        let [b, g, r] = displayed(&raster, width / 2, y, true);
        assert!(b.abs_diff(128) <= 2 && g.abs_diff(128) <= 2 && r >= 253);
        if !thumbnail {
            // A linear sample across the edge should mix red with dark paper.
            let i = ((y * 3 / 4 * width + width / 4 - 1) * 4) as usize;
            let dark = raster.dark.unwrap();
            assert_eq!(dark[i + 3], 0);
            assert_eq!(dark[i..i + 3], dark[i + 4..i + 7]);
        }
    }
}

// Probe a 16-by-16 grid from the top left at both render sizes.
fn check_image_colors(pdf: String, probes: &[(u32, u32, bool)]) {
    let (_dir, engine, events) = open_sample(pdf);
    for (width, thumbnail) in [(612, false), (128, true)] {
        let raster = render(
            &engine,
            &events,
            RenderKey {
                width,
                thumbnail,
                ..key(1)
            },
        );
        for &(x, y, photo) in probes {
            for (dark, paper) in [(false, [255; 3]), (true, [40, 36, 35])] {
                let shown = displayed(&raster, x * width / 16, y * raster.height / 16, dark);
                assert_eq!(shown, if photo { [0, 0, 255] } else { paper });
            }
        }
    }
}

#[test]
fn preserved_full_page_scans_share_one_surface() {
    let stream = "q 612 0 0 792 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /RGB /F /AHx ID ff0000> EI Q";
    let (_dir, engine, events) = open_sample(sample_text_pdf(stream));
    for thumbnail in [false, true] {
        let mut request = RenderKey {
            thumbnail,
            ..key(1)
        };
        let raster = render(&engine, &events, request);
        assert!(raster.dark.is_none());
        assert_eq!(raster.light[..4], [0, 0, 255, 255]);
        request.invert_images = true;
        let inverted = render(&engine, &events, request);
        assert_ne!(inverted.dark.unwrap()[..4], raster.light[..4]);
    }
}

#[test]
fn raster_cap_and_cancellation() {
    let document = open_document(&fixture()).unwrap();
    let pages = [[612., 792.]];
    let large = RenderKey {
        width: u32::MAX,
        ..key(1)
    };
    let turns = std::cell::Cell::new(0);
    let result = raster::render(&document, &pages, large, false, || {
        turns.set(turns.get() + 1);
        turns.get() < 3
    });
    assert!(result.unwrap().is_none());
    assert_eq!(turns.get(), 3);
    let raster = raster::render(&document, &pages, large, false, || true)
        .unwrap()
        .unwrap();
    assert!(raster.width * raster.height <= 8_000_000);
    assert!(raster.width > 2000);
    assert_eq!(
        raster.light.len(),
        (raster.width * raster.height * 4) as usize
    );
}

fn encrypted_fixture() -> tempfile::NamedTempFile {
    use mupdf::pdf::{Encryption, PdfWriteOptions};
    let mut file = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
    let mut options = PdfWriteOptions::default();
    options
        .set_encryption(Encryption::Aes256)
        .set_owner_password("owner")
        .set_user_password("reader");
    open_document(&fixture())
        .unwrap()
        .write_to_with_options(&mut file, options)
        .unwrap();
    file
}

#[test]
fn unlocking_uses_the_open_pdf_even_if_its_path_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("export.pdf");
    let replacement = dir.path().join("new.pdf");
    let mut bytes = std::fs::read(encrypted_fixture().path()).unwrap();
    // AES-256 does not need the trailer ID. Keep the cross-reference offsets intact.
    if let Some(i) = bytes.windows(3).rposition(|s| s == b"/ID") {
        bytes[i + 1..i + 3].copy_from_slice(b"XX");
    }
    std::fs::write(&path, &bytes).unwrap();
    std::fs::write(&replacement, sample_text_pdf("")).unwrap();
    let (engine, events) = Engine::open(path.clone());
    assert!(matches!(next(&events), Event::Password { wrong: false }));
    let new_path = match std::fs::rename(&replacement, &path) {
        Ok(()) => path,
        // Windows can deny renaming an open PDF. In that case the original stays put.
        #[cfg(windows)]
        Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => replacement,
        Err(error) => panic!("replacing open PDF: {error}"),
    };
    engine.password("reader".into());
    let original = opened(&events);
    assert_eq!(original.pages.len(), 24);
    assert!(original.legacy_fingerprint.is_some());
    let unchanged = dir.path().join("unchanged.pdf");
    std::fs::write(&unchanged, bytes).unwrap();
    let (control, events) = Engine::open(unchanged);
    assert!(matches!(next(&events), Event::Password { wrong: false }));
    control.password("reader".into());
    let expected = opened(&events);
    assert_eq!(original.fingerprint, expected.fingerprint);
    assert_eq!(original.legacy_fingerprint, expected.legacy_fingerprint);

    let (_other, events) = Engine::open(new_path);
    let new = opened(&events);
    assert_eq!(new.pages.len(), 1);
    assert_ne!(original.fingerprint, new.fingerprint);
    assert_ne!(original.legacy_fingerprint, new.legacy_fingerprint);
}

#[test]
fn in_place_changes_during_unlock_cancel_the_open() {
    use std::io::{Seek, SeekFrom, Write};
    let mut file = encrypted_fixture();
    let (engine, events) = Engine::open(file.path().to_owned());
    assert!(matches!(next(&events), Event::Password { wrong: false }));
    file.seek(SeekFrom::End(0)).unwrap();
    file.write_all(b"\n% revised\n").unwrap();
    engine.password("reader".into());
    assert!(matches!(next(&events), Event::Failed(_)));
}

#[test]
fn encrypted_retry_and_superseded_work() {
    let file = encrypted_fixture();
    let (engine, events) = Engine::open(file.path().to_owned());
    assert!(matches!(next(&events), Event::Password { wrong: false }));
    engine.password("incorrect".into());
    assert!(matches!(next(&events), Event::Password { wrong: true }));
    engine.request(vec![key(1), key(2)]);
    engine.request(vec![key(24)]);
    engine.find(1, "target".into());
    engine.find(2, "Page 24".into());
    engine.password("reader".into());
    assert_eq!(opened(&events).pages.len(), 24);
    assert!(matches!(next(&events), Event::Rendered(raster) if raster.key == key(24)));
    assert!(
        matches!(next(&events), Event::Found(2, hits) if hits.len() == 1 && hits[0].page == 24)
    );
    drop(engine);
    assert!(events.is_closed());
}

#[test]
fn open_requires_a_regular_file_but_no_extension() {
    let dir = tempfile::tempdir().unwrap();
    let (_engine, events) = Engine::open(dir.path().to_owned());
    assert!(matches!(next(&events), Event::Failed(_)));
    #[cfg(unix)]
    {
        let fifo = dir.path().join("pipe.pdf");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let (_engine, events) = Engine::open(fifo);
        assert!(matches!(next(&events), Event::Failed(_)));
    }
    let path = dir.path().join("document");
    std::fs::copy(fixture(), &path).unwrap();
    let (_engine, events) = Engine::open(path);
    assert_eq!(opened(&events).pages.len(), 24);
}

#[test]
fn failed_open_and_blocked_schemes() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let (_engine, events) = Engine::open(file.path().to_owned());
    assert!(matches!(next(&events), Event::Failed(_)));
    for uri in [
        "relative/path",
        "data:text/html,test",
        "file:///tmp/x",
        "javascript:void(0)",
        "shell:test",
    ] {
        assert_eq!(document::external(uri), None);
    }
    for uri in [
        "https://example.org/",
        "http://example.org/",
        "ftp://example.org/",
        "mailto:hello@example.org",
        "tel:1234",
    ] {
        assert_eq!(document::external(uri).as_deref(), Some(uri));
    }
}

fn sample_text_pdf(stream: &str) -> String {
    sample_rotated_pdf(stream, 0)
}
fn sample_rotated_pdf(stream: &str, rotation: u16) -> String {
    sample_pdf(stream, rotation, None)
}

fn sample_pdf(stream: &str, rotation: u16, extra: Option<(&str, &[&str])>) -> String {
    let resource = extra
        .map(|(kind, _)| format!("/{kind} << /Im 8 0 R >> "))
        .unwrap_or_default();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /Rotate {rotation} /MediaBox [0 0 612 792] /Resources << {resource}/Font << /F1 4 0 R /F2 5 0 R /F3 7 0 R >> >> /Contents 6 0 R >>"
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_string(),
        format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    ];
    if let Some((_, extra_objects)) = extra {
        objects.extend(extra_objects.iter().map(|object| object.to_string()));
    }
    let size = objects.len() + 1;
    let mut data = "%PDF-1.6\n".to_string();
    let mut xref = String::new();
    for (index, object) in objects.iter().enumerate() {
        xref.push_str(&format!("{:010} 00000 n \n", data.len()));
        data.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let start = data.len();
    data.push_str(&format!("xref\n0 {size}\n0000000000 65535 f \n{xref}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"));
    data
}

#[test]
fn base14_loader_reserves_exact_names_and_keeps_system_fallback() {
    assert!(*CONFIGURED);
    let hints = FontHints {
        needs_exact_metrics: true,
        ..Default::default()
    };
    for name in BASE14 {
        let font = Base14Fonts.load_font(name, hints).unwrap();
        assert_eq!(font.name(), name);
    }
    for name in ["Arial", "HelveticaNeue", "ABCDEF+Helvetica", "../Helvetica"] {
        assert!(Base14Fonts.load_font(name, hints).is_none());
    }
    let bold = FontHints {
        bold: true,
        ..hints
    };
    assert!(Base14Fonts.load_font("Helvetica", bold).is_none());
    assert!(
        Base14Fonts
            .load_font("Helvetica-Bold", bold)
            .unwrap()
            .is_bold()
    );
}

#[test]
fn concurrent_short_lived_workers_render_base14_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("base14.pdf");
    let stream = "BT /F1 20 Tf 40 700 Td (First:) Tj /F2 20 Tf (BOLD) Tj ET";
    std::fs::write(&path, sample_text_pdf(stream)).unwrap();
    for _ in 0..3 {
        let workers = [Engine::open(path.clone()), Engine::open(path.clone())];
        for (engine, events) in &workers {
            opened(events);
            engine.request(vec![key(1)]);
        }
        for (_, events) in &workers {
            let Event::Rendered(raster) = next(events) else {
                panic!("expected rendered page")
            };
            let text = raster.text.unwrap();
            assert_eq!(text.copy(0..text.glyphs.len()), "First:BOLD");
        }
    }
}

#[test]
fn only_pages_with_imported_highlights_build_legacy_offsets() {
    let (engine, events) = Engine::open(fixture());
    opened(&events);
    let page = |n| render(&engine, &events, key(n)).text.unwrap();
    assert!(page(1).legacy_offsets.is_empty());
    engine.legacy_pages([1, 1]);
    assert!(!page(1).legacy_offsets.is_empty());
    assert!(page(2).legacy_offsets.is_empty());
}

#[test]
fn legacy_items_match_pdfjs_for_spaces_empty_items_and_position_changes() {
    // Measured with PDF.js 6.5.438 getTextContent({ disableNormalization: true }).
    // "First", " ", "Second", "Other line" and "First", "", "Second",
    // "Other line" both put Second at item 2, even without a glyph in item 1.
    for (operators, item, offset) in [
        ("(First) Tj 100 0 Td (Second) Tj", 2, 0),
        ("(First) Tj 0 -35 Td /F2 20 Tf (Second) Tj", 2, 0),
        ("(First) Tj 0 -35 Td /F1 17 Tf (Second) Tj", 2, 0),
        ("(First) Tj /F1 10 Tf 2 0 0 2 79 700 Tm (Second) Tj", 1, 0),
        ("(First) Tj 1 0 0 1.2 79 700 Tm (Second) Tj", 0, 5),
        ("/P BMC (First) Tj EMC (Second) Tj", 1, 0),
        ("(First) Tj /P BMC ( ) Tj EMC (Second) Tj", 2, 0),
        ("(First ) Tj /F2 20 Tf (Second) Tj", 2, 0),
        ("(First) Tj /F2 20 Tf ( Second) Tj", 2, 0),
        ("[(First) -700 (Second)] TJ", 2, 0),
        ("(First    Second) Tj", 2, 0),
        ("(First) Tj 30 0 Td (Second) Tj", 1, 0),
        ("(First) Tj 0 -10 Td (Second) Tj", 1, 0),
        ("(First) Tj 1 0 0 rg (Second) Tj", 0, 5),
        // Tz changes the advances, but PDF.js keeps the font and font size.
        ("(First) Tj 90 Tz (Second) Tj", 0, 5),
        ("(First ) Tj 90 Tz (Second) Tj", 0, 6),
        ("(First) Tj 90 Tz 0 -35 Td (Second) Tj", 1, 0),
        ("90 Tz (First) Tj 120 Tz (Second) Tj", 0, 5),
        ("0 1 -1 0 100 300 Tm (First) Tj 90 Tz (Second) Tj", 0, 5),
        // 25 * sqrt(0.64) == 20. The geometric mean hides a real Tf change.
        ("(First) Tj 64 Tz /F1 25 Tf (Second) Tj", 1, 0),
        ("(First) Tj 64 Tz /F1 25 Tf 0 -35 Td (Second) Tj", 2, 0),
        ("(First) Tj 90 Tz /F2 20 Tf (Second) Tj", 1, 0),
        ("90 Tz [(First) -640 (Second)] TJ", 0, 6),
        ("120 Tz [(First) -525 (Second)] TJ", 2, 0),
        ("90 Tz (First) Tj 36 -5 Td (Second) Tj", 0, 5),
        ("(First) Tj 40 0 Td (Second) Tj", 0, 5),
        ("(First) Tj 41 0 Td (Second) Tj", 0, 6),
        ("[(First) -300 (Second)] TJ", 0, 6),
        ("(  First  Second ) Tj", 0, 6),
        (r"(First \256Second) Tj", 0, 7), // StandardEncoding fi ligature.
    ] {
        let stream = format!("BT /F1 20 Tf 40 700 Td {operators} 0 -35 Td (Other line) Tj ET");
        let text = legacy_text(sample_text_pdf(&stream));
        assert_eq!(text.legacy_offsets.len(), item + 2, "{operators}");
        let second = text.legacy_range(item, offset, item, offset + 6).unwrap();
        assert_eq!(text.copy(second), "Second", "{operators}");
        let other = text.legacy_range(item + 1, 0, item + 1, 10).unwrap();
        assert_eq!(text.copy(other), "Other line", "{operators}");
    }
}

#[test]
fn legacy_item_two_tracks_transforms_and_explicit_spaces() {
    // PDF.js 6.5.438 getTextContent({ disableNormalization: true }). Each
    // stream has two more lines after TJ, so a misplaced split still yields
    // valid item indices that would silently highlight the wrong word.
    for (operators, first, saved) in [
        (
            "(First) Tj 0.8 0 0 0.8 40 665 Tm (Second) Tj",
            "First",
            "Othe",
        ),
        (
            "<4669727374> Tj 0.8 0 0 0.8 40 665 Tm <5365636f6e64> Tj",
            "First",
            "Othe",
        ),
        (
            r"(First \(x\)\\) Tj 0.8 0 0 0.8 40 665 Tm (Second) Tj",
            "First (x)\\",
            "Othe",
        ),
        (
            r"(F\151rst) Tj 0.8 0 0 0.8 40 665 Tm (Second) Tj",
            "First",
            "Othe",
        ),
        (
            r"[(Fi)<7273> (\164)] TJ /F1 10 Tf 2 0 0 2 40 665 Tm <53 65 63 6f 6e 64> Tj",
            "First",
            "Seco",
        ),
        (
            "(First) Tj /F1 10 Tf 2 0 0 2 40 665 Tm (Second) Tj",
            "First",
            "Seco",
        ),
        (
            "(First) Tj /F2 20 Tf ( ) Tj /F1 20 Tf (Second) Tj",
            "First",
            "Seco",
        ),
        (
            "(First) Tj /F1 10 Tf ( ) Tj /F1 20 Tf (Second) Tj",
            "First",
            "Seco",
        ),
        (
            "(First) Tj /F1 20 Tf ( ) Tj /F1 20 Tf (Second) Tj",
            "First Second",
            "Last",
        ),
        (
            "1.2 0 0 1 40 700 Tm [(First) -550 (Second)] TJ",
            "First Second",
            "Last",
        ),
        (
            "0.8 0 0 1 40 700 Tm [(First) -650 (Second)] TJ",
            "First",
            "Seco",
        ),
        (
            "1 0 0 1.2 40 700 Tm [(First) -650 (Second)] TJ",
            "First",
            "Seco",
        ),
        (
            "1.2 0 0 1 0 0 cm [(First) -550 (Second)] TJ",
            "First Second",
            "Last",
        ),
        (
            "0 1.2 -1 0 100 300 Tm [(First) -550 (Second)] TJ",
            "First Second",
            "Last",
        ),
        ("120 Tz [(First) -550 (Second)] TJ", "First", "Seco"),
        (
            "1.2 0 0 1 40 700 Tm 90 Tz [(First) -650 (Second)] TJ",
            "First Second",
            "Last",
        ),
        ("[(First ) 200 (Second)] TJ", "First", "Seco"),
        ("[(First) 200 ( Second)] TJ", "First", "Seco"),
        ("[(First) -78 (Second)] TJ", "FirstSecond", "Last"),
        ("[(First  ) 480 (Second)] TJ", "FirstSecond", "Last"),
        ("[(First ) 247 (Second)] TJ", "First", "Seco"),
        ("[(First ) 249 (Second)] TJ", "FirstSecond", "Last"),
        ("[(First ) 175 (Second)] TJ", "First Second", "Last"),
        ("[(First ) 177 (Second)] TJ", "First", "Seco"),
        ("90 Tz [(First ) 170 (Second)] TJ", "First", "Seco"),
        ("120 Tz [(First ) 190 (Second)] TJ", "First Second", "Last"),
        (
            "1.2 0 0 1 40 700 Tm [(First ) 180 (Second)] TJ",
            "First",
            "Seco",
        ),
        (
            "1.2 0 0 1 40 700 Tm [(First) -93 (Second)] TJ",
            "FirstSecond",
            "Last",
        ),
    ] {
        let stream = format!(
            "BT /F1 20 Tf 40 700 Td {operators} 0 -35 Td (Other line) Tj 0 -35 Td (Last part) Tj ET"
        );
        let text = legacy_text(sample_text_pdf(&stream));
        let range = text.legacy_range(2, 0, 2, 4).unwrap();
        assert_eq!(text.copy(range), saved, "{operators}");
        assert_eq!(text.legacy_offsets[0].len(), first.len() + 1, "{operators}");
    }
}

fn legacy_text(pdf: String) -> PageText {
    let (_dir, engine, events) = open_sample(pdf);
    engine.legacy_pages([1]);
    render(&engine, &events, key(1)).text.unwrap()
}

#[test]
fn legacy_object_boundaries_require_aligned_text() {
    let image = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
        /BitsPerComponent 8 /Length 1 >>\nstream\nx\nendstream";
    for draw in ["/Im Do BT /F1 10 Tf", "q 1 0 0 1 40 680 cm /Im Do Q BT"] {
        let stream = format!(
            "BT /F1 10 Tf 40 700 Td (First) Tj ET {draw} 40 655 Td (Second) Tj 0 -45 Td (Third) Tj ET"
        );
        let text = legacy_text(sample_pdf(&stream, 0, Some(("XObject", &[image]))));
        assert_eq!(text.legacy_offsets.len(), 4, "{draw}");
        assert_eq!(text.legacy_offsets[1], [None]);
        assert_eq!(text.copy(text.legacy_range(2, 0, 2, 4).unwrap()), "Seco");
    }

    // A form can draw extra text that is absent from the outer stream.
    let body = "BT /F1 10 Tf 40 680 Td (From form) Tj ET";
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> \
        /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    );
    let stream =
        "BT /F1 10 Tf 40 700 Td (First) Tj ET /Im Do BT /F1 10 Tf 40 655 Td (Second) Tj ET";
    let text = legacy_text(sample_pdf(stream, 0, Some(("XObject", &[&form]))));
    assert!(text.copy(0..text.glyphs.len()).contains("From form"));
    assert!(text.legacy_offsets.is_empty());
}

#[test]
fn legacy_gap_at_the_item_limit_keeps_only_certain_positions() {
    // At -600 PDF.js 6.5.438 yields one item at 10 pt but three at 12 pt.
    // Both sides of the limit still have unambiguous saved offsets.
    for size in [10, 12] {
        for (gap, expected) in [(599, Some("Thir")), (600, None), (601, Some("Seco"))] {
            let stream = format!(
                "BT /F1 {size} Tf 40 700 Td [(First) -{gap} (Second)] TJ \
                0 -45 Td (Other line) Tj 0 -45 Td (Third line) Tj ET"
            );
            let text = legacy_text(sample_text_pdf(&stream));
            let saved = text.legacy_range(2, 0, 2, 4).map(|range| text.copy(range));
            assert_eq!(saved.as_deref(), expected, "{stream}");
            assert_eq!(text.copy(text.legacy_range(0, 0, 0, 5).unwrap()), "First");
            assert!(text.copy(0..text.glyphs.len()).starts_with("First Second"));
        }
    }
}

#[test]
fn legacy_balanced_literals_do_not_hide_marks_or_create_boundaries() {
    for label in [
        "(the (data) field)",
        r"(the \(data\) field)",
        r"(one (two (three \(ok\)) four) Do /P BMC)",
    ] {
        let stream = format!("BT /F1 10 Tf 40 700 Td {label} Tj 0 -35 Td (national) Tj ET");
        let text = legacy_text(sample_text_pdf(&stream));
        assert_eq!(text.legacy_offsets.len(), 2, "{label}");
        assert_eq!(text.copy(text.legacy_range(1, 0, 1, 4).unwrap()), "nati");
    }
}

#[test]
fn legacy_ambiguous_scaling_does_not_guess_item_indices() {
    // Both Tz and Tm could explain a 1.2-wide span, with different splits.
    let stream = "BT /F1 20 Tf 40 700 Td 120 Tz (Heading) Tj
        100 Tz 1.2 0 0 1 40 665 Tm [(First) -550 (Second)] TJ
        0 -35 Td (Other line) Tj 0 -35 Td (Last part) Tj ET";
    let text = legacy_text(sample_text_pdf(stream));
    assert!(text.legacy_range(3, 0, 3, 4).is_none());
    assert_eq!(text.copy(0..7), "Heading");
}

#[test]
fn legacy_unaligned_text_never_guesses_marked_or_scaled_boundaries() {
    // StandardEncoding octal 256 is a single fi ligature. Its decoded byte
    // cannot be aligned one-to-one with the f and i in the selection text.
    for operators in [
        "(First) Tj /P BMC (Second) Tj EMC",
        "(First) Tj 0.8 0 0 0.8 40 665 Tm (Second) Tj",
    ] {
        let stream = format!(
            r"BT /F1 20 Tf 40 700 Td {operators} 0 -35 Td (Other line) Tj 0 -35 Td (\256) Tj ET"
        );
        let text = legacy_text(sample_text_pdf(&stream));
        assert!(text.legacy_offsets.is_empty(), "{operators}");
        assert!(text.copy(0..text.glyphs.len()).ends_with("Other line\nfi"));
    }
}

#[test]
fn legacy_marked_content_flushes_items_and_keeps_empty_line_breaks() {
    // A later escaped string must not discard the earlier BMC/EMC boundaries.
    for (marked, tail) in [
        ("(First) Tj /P BMC (Second) Tj", "(Last part)"),
        ("(First) Tj /P << /MCID 0 >> BDC (Second) Tj", "(Last part)"),
        ("<4669727374> Tj /P BMC <5365636F6E64> Tj", "(Last part)"),
        ("(First) Tj /P BMC (Second) Tj", r"(He said \(test\))"),
    ] {
        let stream = format!(
            "BT /F1 20 Tf 40 700 Td {marked} EMC 0 -35 Td (Other line) Tj 0 -35 Td {tail} Tj ET"
        );
        let text = legacy_text(sample_text_pdf(&stream));
        assert_eq!(text.legacy_offsets.len(), 5);
        assert_eq!(text.copy(text.legacy_range(1, 0, 1, 4).unwrap()), "Seco");
        assert_eq!(text.copy(text.legacy_range(1, 0, 1, 6).unwrap()), "Second");
        assert_eq!(text.legacy_offsets[2], [None]);
        assert_eq!(text.copy(text.legacy_range(3, 0, 3, 5).unwrap()), "Other");
    }
}

#[test]
fn legacy_scaled_text_keeps_the_highlight_on_the_third_line() {
    let stream = "BT /F1 20 Tf 40 700 Td 90 Tz [(First:) -650 (Name)] TJ
        0 -35 Td (Other line) Tj 0 -35 Td (The end) Tj ET";
    let text = legacy_text(sample_text_pdf(stream));
    // PDF.js returned three items: "First: Name", "Other line", "The end".
    let saved = text.legacy_range(2, 0, 2, 4).unwrap();
    assert_eq!(text.copy(saved), "The ");
    assert_eq!(text.legacy_offsets.len(), 3);
}

#[test]
fn legacy_items_split_on_font_or_size_without_adding_line_breaks() {
    // The reference PDF.js text items are "First:", "BOLD", "Other line".
    for font in ["/F2 20", "/F1 18"] {
        let stream = format!(
            "BT /F1 20 Tf 40 700 Td (First:) Tj {font} Tf (BOLD) Tj 0 -35 Td (Other line) Tj ET"
        );
        let (_dir, engine, events) = open_sample(sample_text_pdf(&stream));
        engine.legacy_pages([1]);
        let text = render(&engine, &events, key(1)).text.unwrap();
        assert_eq!(text.legacy_offsets.len(), 3);
        assert_eq!(text.copy(text.legacy_range(1, 0, 1, 4).unwrap()), "BOLD");
        assert_eq!(
            text.copy(text.legacy_range(2, 0, 2, 10).unwrap()),
            "Other line"
        );
        assert!(text.legacy_range(1, 0, 1, 5).is_none());
        assert_eq!(text.copy(0..20), "First:BOLD\nOther line");
        let hits = search(&engine, &events, 1, "first:bold");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rects.len(), 1);
    }
}

#[test]
fn legacy_offsets_are_utf16_not_bytes_or_glyph_counts() {
    let text = PageText {
        directions: vec![0],
        legacy_offsets: vec![vec![Some(0), Some(1), None, Some(2), Some(3)]],
        glyphs: "Č𐐷č"
            .chars()
            .map(|ch| Glyph {
                ch,
                space_before: false,
                suppressed: false,
                rect: [0.; 4],
                line: 0,
            })
            .collect(),
    };
    assert_eq!(text.legacy_range(0, 1, 0, 3), Some(1..2));
    assert!(text.legacy_range(0, 1, 0, 2).is_none());
    assert!(text.legacy_range(1, 0, 1, 1).is_none());
}

/// Measure raster delivery without UI scheduling or a retained page cache.
/// Set PPM_BENCH_PDF to another synthetic document and PPM_BENCH_THEME to
/// "invert" to measure image inversion instead of preserving images.
#[test]
#[ignore = "manual release throughput measurement"]
fn raster_throughput() {
    let path = std::env::var_os("PPM_BENCH_PDF")
        .map(PathBuf::from)
        .unwrap_or_else(fixture);
    let theme = std::env::var("PPM_BENCH_THEME").unwrap_or_else(|_| "preserve".into());
    let start = Instant::now();
    let (engine, events) = Engine::open(path);
    let count = opened(&events).pages.len();
    let requested = Instant::now();
    engine.request(
        (1..=count)
            .map(|page| RenderKey {
                width: 1200,
                invert_images: theme == "invert",
                ..key(page)
            })
            .collect(),
    );
    let mut previous = requested;
    let mut intervals = Vec::new();
    for page in 1..=count {
        let Event::Rendered(raster) = events.recv_blocking().unwrap() else {
            panic!("Raster failed")
        };
        assert_eq!(raster.key.page, page);
        let now = Instant::now();
        intervals.push((now - previous).as_secs_f64() * 1000.);
        previous = now;
    }
    let elapsed = previous - requested;
    let first = intervals[0] + (requested - start).as_secs_f64() * 1000.;
    intervals.sort_by(f64::total_cmp);
    eprintln!(
        "{count} pages, {theme}: first {first:.2} ms including open, {:.1} pages/s, p50 {:.2} ms, p95 {:.2} ms",
        count as f64 / elapsed.as_secs_f64(),
        intervals[count / 2],
        intervals[count * 95 / 100]
    );
}

#[test]
fn short_pdfs_keep_the_original_js_lookup_and_intrinsic_rotation() {
    // Measured with the reference PDF.js build. An absent, truncated or
    // all-zero first ID falls back to the zero-padded original document.
    for (id, expected) in [
        ("", "30ae6da38ce19fb24d8229c24930c4e3"),
        ("abab", "ff45ca3a13577b1556b93bf3740229bd"),
        (
            "00000000000000000000000000000000",
            "9a693924b71922a9ba675e98306a5555",
        ),
        (
            "00deadbeef0011223344556677889900",
            "00deadbeef0011223344556677889900",
        ),
    ] {
        let pdf = format!(
            concat!(
                "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
                "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
                "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] /Rotate 90 >>\nendobj\n",
                "xref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \n",
                "trailer\n<< /Root 1 0 R /Size 4 /ID [<{}><11111111111111111111111111111111>] >>\n",
                "startxref\n197\n%%EOF\n"
            ),
            id
        );
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Příloha пример.pdf");
        std::fs::write(&path, &pdf).unwrap();
        let (engine, events) = Engine::open(path.clone());
        let info = opened(&events);
        assert_eq!(info.pages, [[200., 100.]]);
        if id == expected {
            assert_eq!(info.fingerprint, expected);
            assert_eq!(info.legacy_fingerprint, None);
        } else {
            assert_eq!(info.legacy_fingerprint.as_deref(), Some(expected));
            assert!(info.fingerprint.starts_with("sha256:"));
        }
        let raster = render(&engine, &events, key(1));
        assert_eq!(raster.height, 250);
        assert!(raster.text.unwrap().glyphs.is_empty());
        assert_eq!(std::fs::read_to_string(path).unwrap(), pdf);
    }
}

#[test]
fn find_completes_for_nonempty_queries_that_fold_to_nothing() {
    let (engine, events) = Engine::open(fixture());
    opened(&events);
    engine.find(1, "\u{301}".into());
    assert!(matches!(next(&events), Event::Found(1, hits) if hits.is_empty()));
    engine.find(2, "  ".into());
    render(&engine, &events, key(1));
}

#[test]
fn pause_defers_find_and_cancels_an_in_progress_copy() {
    let file = encrypted_fixture();
    let (engine, events) = Engine::open(file.path().to_owned());
    assert!(matches!(next(&events), Event::Password { wrong: false }));
    // Queue both tasks with two rasters. Backpressure on raster #2 stops
    // the worker immediately after the first page of each text task.
    engine.request(vec![key(1), key(2)]);
    engine.find(1, "target".into());
    engine.copy(1, (1, 0), (24, usize::MAX));
    engine.password("reader".into());
    opened(&events);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !engine.pending.lock().unwrap().pages.is_empty() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    engine.pause(true);
    assert!(matches!(next(&events), Event::Rendered(raster) if raster.key == key(1)));
    assert!(matches!(next(&events), Event::Rendered(raster) if raster.key == key(2)));
    thread::sleep(Duration::from_millis(20));
    assert!(events.is_empty());
    engine.pause(false);
    assert!(matches!(next(&events), Event::Found(1, hits) if hits.len() == 72));
    engine.copy(2, (1, 0), (1, 5));
    assert!(matches!(next(&events), Event::Copied(2, value) if value == "Page 1"));
}

#[test]
fn deactivation_cancels_copy_without_pausing_find() {
    let file = encrypted_fixture();
    let (engine, events) = Engine::open(file.path().to_owned());
    assert!(matches!(next(&events), Event::Password { wrong: false }));
    engine.copy(1, (1, 0), (1, 5));
    engine.cancel_copy();
    engine.find(2, "target".into());
    engine.password("reader".into());
    opened(&events);
    assert!(matches!(next(&events), Event::Found(2, hits) if hits.len() == 72));
}

#[test]
fn background_tabs_finish_edits_while_find_stays_paused() {
    let file = encrypted_fixture();
    let (engine, events) = Engine::open(file.path().to_owned());
    assert!(matches!(next(&events), Event::Password { wrong: false }));
    engine.markup(1, (1, 0), (24, usize::MAX), Style::Strike);
    engine.find(2, "target".into());
    engine.pause(true);
    engine.password("reader".into());
    opened(&events);
    assert!(
        matches!(next(&events), Event::Markup(1, MarkupResult::Add(marks, _)) if marks.len() == 24)
    );
    assert!(events.is_empty());
    engine.pause(false);
    assert!(matches!(next(&events), Event::Found(2, hits) if hits.len() == 72));
}

#[test]
fn markup_returns_all_selected_pages_together_without_rendering() {
    let (engine, events) = Engine::open(fixture());
    opened(&events);
    let style = Style::Highlight(0xff87b9);
    engine.markup(1, (24, usize::MAX), (1, 0), style);
    let Event::Markup(1, MarkupResult::Add(marks, _)) = next(&events) else {
        panic!("Markup failed")
    };
    assert_eq!(marks.len(), 24);
    for (index, mark) in marks.iter().enumerate() {
        assert_eq!(mark.page, index + 1);
        assert_eq!(mark.style, style);
        assert!(!mark.rects.is_empty());
        assert_eq!(mark.range.as_ref().unwrap().start, 0);
    }
    engine.markup(2, (1, 6), (2, 5), Style::Underline);
    let Event::Markup(2, MarkupResult::Add(partial, _)) = next(&events) else {
        panic!("Partial markup failed")
    };
    assert_eq!(partial.len(), 2);
    assert_eq!(partial[0].range.as_ref().unwrap().start, 6);
    assert_eq!(partial[1].range, Some(0..6));
    assert_eq!(partial[1].rects, marks[1].rects[..1]);
    engine.markup(3, (1, 0), (25, 0), Style::Strike);
    assert!(matches!(next(&events), Event::MarkupFailed(3, _)));
}

#[test]
fn copy_includes_offscreen_pages_and_reversed_ranges_without_rasters() {
    let (engine, events) = Engine::open(fixture());
    opened(&events);
    engine.copy(1, (1, 0), (24, usize::MAX));
    let Event::Copied(1, content) = next(&events) else {
        panic!("Copy all failed")
    };
    assert!(content.starts_with("Page 1\nalpha target"));
    assert!(content.contains("Destination heading\nPage 13"));
    assert!(content.contains("Page 24\nalpha target"));
    assert_eq!(content.matches("target").count(), 72);
    engine.copy(2, (2, 5), (1, 6));
    let Event::Copied(2, part) = next(&events) else {
        panic!("Reversed copy failed")
    };
    assert_eq!(
        part,
        "alpha target\nbeta target\nsplit\ntarget\ninter-\nnational\nPage 2"
    );
    engine.copy(3, (0, 0), (1, usize::MAX));
    assert!(matches!(next(&events), Event::CopyFailed(3, _)));
}

#[test]
fn markup_follows_the_intrinsic_text_direction_after_reopening() {
    let (_dir, engine, events) = open_sample(sample_rotated_pdf(
        "BT /F1 20 Tf 40 400 Td (Words Along The Page) Tj ET",
        90,
    ));
    let text = render(&engine, &events, key(1)).text.unwrap();
    for style in [Style::Underline, Style::Strike] {
        let mark = Markup::from_text(1, style, &text, 0..text.glyphs.len());
        let mark: Markup = serde_json::from_slice(&serde_json::to_vec(&mark).unwrap()).unwrap();
        assert_eq!(mark.directions, [90]);
        let [left, top, right, bottom] = mark.rects[0];
        assert!(bottom - top > right - left);
    }
}

#[test]
fn find_and_copy_respect_positioned_word_gaps_without_shifting_ranges() {
    let (_dir, engine, events) = open_sample(sample_text_pdf(
        "BT /F1 20 Tf 40 700 Td [(First) -130 (Second)] TJ ET",
    ));
    let text = render(&engine, &events, key(1)).text.unwrap();
    assert_eq!(text.word_at(6), 5..11);
    for (id, query, expected) in [
        (1, "First Second", 1),
        (2, "FirstSecond", 0),
        (3, "Second", 1),
    ] {
        let hits = search(&engine, &events, id, query);
        assert_eq!(hits.len(), expected, "{query}");
        for hit in hits {
            assert_eq!(text.copy(hit.range.clone()), query);
            assert_eq!(hit.rects, text.rects(hit.range));
            assert_eq!(&hit.snippet[hit.matched], query);
        }
    }
}

#[test]
fn transformed_word_gaps_match_pdfjs_for_copy_find_and_selection() {
    // The first two cases have identical MuPDF geometry. PDF.js applies the
    // Tz stretch to the gap but factors out Tm and cm scaling.
    for (operators, separated) in [
        ("120 Tz [(First) -88 (Second)] TJ", true),
        ("1.2 0 0 1 40 700 Tm [(First) -88 (Second)] TJ", false),
        ("80 Tz [(First) -110 (Second)] TJ", false),
        ("0.8 0 0 1 40 700 Tm [(First) -110 (Second)] TJ", true),
        ("80 Tz [(First) -118 (Second)] TJ", false),
        ("0.8 0 0 1 40 700 Tm [(First) -118 (Second)] TJ", true),
        ("(First) Tj 0.8 0 0 1 80.764 700 Tm (Second) Tj", true),
        ("(First) Tj 1.2 0 0 1 81.132 700 Tm (Second) Tj", false),
        ("1.2 0 0 1 0 0 cm [(First) -98 (Second)] TJ", false),
        ("0 1.2 -1 0 100 300 Tm [(First) -98 (Second)] TJ", false),
        (
            "1.2 0 0 1 40 700 Tm 90 Tz [(First) -110 (Second)] TJ",
            false,
        ),
        ("1.2 0 0 1 40 700 Tm 120 Tz [(First) -88 (Second)] TJ", true),
        ("[(First ) 200 (Second)] TJ", true),
        ("[(First ) 249 (Second)] TJ", false),
        ("[(First) 249 ( Second)] TJ", false),
        ("[(First  ) 480 (Second)] TJ", false),
        ("120 Tz [(First ) 249 (Second)] TJ", true),
        ("(First Second) Tj", true),
        ("(First   Second) Tj", true),
    ] {
        let stream = format!("BT /F1 20 Tf 40 700 Td {operators} ET");
        let (_dir, engine, events) = open_sample(sample_text_pdf(&stream));
        let text = render(&engine, &events, key(1)).text.unwrap();
        let full = 0..text.glyphs.len();
        let second = full.end - 6..full.end;
        let expected = if separated {
            "First Second"
        } else {
            "FirstSecond"
        };
        assert_eq!(text.copy(full.clone()), expected, "{operators}");
        assert_eq!(text.copy(second.clone()), "Second", "{operators}");
        assert_eq!(
            text.word_at(2),
            if separated { 0..5 } else { full.clone() },
            "{operators}"
        );
        assert_eq!(
            text.word_at(second.start),
            if separated {
                second.clone()
            } else {
                full.clone()
            },
            "{operators}"
        );
        for (id, query) in ["First Second", "FirstSecond", "Second"]
            .into_iter()
            .enumerate()
        {
            let hits = search(&engine, &events, id as u64, query);
            assert_eq!(
                hits.len(),
                usize::from(query == expected || query == "Second"),
                "{operators}"
            );
            for hit in hits {
                assert_eq!(&hit.snippet[hit.matched], query, "{operators}");
                assert_eq!(
                    hit.range,
                    if query == "Second" { &second } else { &full }.clone(),
                    "{operators}"
                );
                assert_eq!(hit.rects, text.rects(hit.range));
            }
        }
    }
}

#[test]
fn ligature_components_have_visible_hits_and_keep_their_item_offset() {
    for rotation in [0, 90, 180, 270] {
        let pdf = sample_rotated_pdf(r"BT /F1 20 Tf 40 700 Td (\256le \257) Tj ET", rotation);
        let (_dir, engine, events) = open_sample(pdf);
        engine.legacy_pages([1]);
        let text = render(&engine, &events, key(1)).text.unwrap();
        assert_eq!(text.copy(0..7), "file fl");
        assert_eq!(text.legacy_range(0, 4, 0, 5), Some(5..7));
        for (index, query) in [(1, "i"), (1, "ile"), (6, "l")] {
            let hits = search(&engine, &events, index as u64, query);
            assert_eq!(hits.len(), if query == "l" { 2 } else { 1 });
            let hit = hits.last().unwrap();
            assert_eq!(text.copy(hit.range.clone()), query);
            assert_eq!(hit.rects.len(), 1, "{query} at {rotation} degrees");
            let [x0, y0, x1, y1] = hit.rects[0];
            assert!(x1 > x0 && y1 > y0);
            let [l, t, r, b] = text.glyphs[index].rect;
            let center = [(l + r) / 2., (t + b) / 2.];
            assert_eq!(text.nearest(center), Some(index));
            assert!((x0..=x1).contains(&center[0]) && (y0..=y1).contains(&center[1]));
        }
    }
}

#[test]
fn words_stop_at_punctuation_and_keep_internal_apostrophes() {
    let (_dir, engine, events) = open_sample(sample_text_pdf(
        r"BT /F1 20 Tf 40 700 Td (alpha,beta!) Tj 0 -35 Td (can\047t stop.) Tj ET",
    ));
    let text = render(&engine, &events, key(1)).text.unwrap();
    for (index, word) in [
        (0, "alpha"),
        (5, ","),
        (7, "beta"),
        (10, "!"),
        (12, "can’t"),
        (18, "stop"),
    ] {
        assert_eq!(text.copy(text.word_at(index)), word);
    }
}

#[test]
fn find_ignores_padding_at_hyphenated_line_breaks() {
    for (first, second) in [
        ("inter- ", "national"),
        ("inter-", " national"),
        ("inter-  ", "  national"),
    ] {
        let stream = format!("BT /F1 14 Tf 40 700 Td ({first}) Tj 0 -35 Td ({second}) Tj ET");
        let (_dir, engine, events) = open_sample(sample_text_pdf(&stream));
        let text = render(&engine, &events, key(1)).text.unwrap();
        let hits = search(&engine, &events, 1, "international");
        assert_eq!(hits.len(), 1, "{first:?} {second:?}");
        let hit = &hits[0];
        assert_eq!(hit.range, 0..text.glyphs.len());
        assert_eq!(hit.rects.len(), 2);
        assert_eq!(hit.rects, text.rects(hit.range.clone()));
        assert_eq!(&hit.snippet[hit.matched.clone()], "inter- national");
        let hits = search(&engine, &events, 2, "national");
        assert_eq!(text.copy(hits[0].range.clone()), "national");
    }
}

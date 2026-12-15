//! Exercise GPUI's actual focus tree, input dispatch and compositing with the
//! asynchronous document worker. All files, preferences and clipboard entries
//! belong to the test platform.
use super::{Duration, SavedWindow, Shape, Storage, Viewer};
use crate::{
    annotations::{COLORS, Style},
    menus,
    smoke::PDF,
};
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, point, px, size};
use gpui::{TestAppContext, VisualTestContext};
use std::time::Instant;
use tempfile::TempDir;

fn mount(cx: &mut TestAppContext) -> (TempDir, Entity<Viewer>, &mut VisualTestContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("viewer.pdf");
    std::fs::write(&path, PDF).unwrap();
    let store = Storage::isolated(dir.path().join("profile")).unwrap();
    cx.background_executor.allow_parking();
    cx.update(menus::setup);
    let (view, cx) = cx.add_window_view(|w, cx| {
        Viewer::new(store, SavedWindow::default(), vec![path], None, w, cx)
    });
    cx.simulate_resize(size(px(960.), px(760.)));
    wait(&view, cx, "initial page and thumbnail", |v| {
        v.tab().text.contains_key(&1)
            && v.tab().image(1, false).is_some()
            && v.tab().image(1, true).is_some()
    });
    (dir, view, cx)
}

#[track_caller]
fn wait(
    view: &Entity<Viewer>,
    cx: &mut VisualTestContext,
    what: &str,
    ready: impl Fn(&Viewer) -> bool,
) {
    // The MuPDF worker is a real OS thread outside GPUI's virtual test clock.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| ready(v)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn primary(cx: &mut VisualTestContext, key: &str) {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.simulate_keystrokes(&format!("{modifier}-{key}"));
}

#[gpui::test]
fn keyboard_navigation_and_virtualized_pages(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("right");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 2);
    cx.simulate_keystrokes("g");
    cx.simulate_keystrokes("2 4");
    cx.simulate_keystrokes("enter");
    wait(&view, cx, "last page", |v| {
        v.tab().image(24, false).is_some()
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.page, 24);
        assert!(v.tab().image(1, false).is_none());
        assert!(!v.tab().text.contains_key(&1));
    });
    cx.simulate_resize(size(px(760.), px(560.)));
    cx.simulate_scale_factor_change(2.);
    cx.simulate_keystrokes("shift-r");
    if !view.read_with(cx, |v, _| v.dark) {
        cx.simulate_keystrokes("d");
    }
    wait(&view, cx, "rotated dark paper and thumbnail", |v| {
        [true, false].into_iter().all(|thumbnail| {
            v.tab()
                .rasters
                .keys()
                .any(|k| k.page == 24 && k.thumbnail == thumbnail && k.dark && k.rotation == 90)
        })
    });
    cx.simulate_keystrokes("l");
    wait(&view, cx, "light paper in dark appearance", |v| {
        v.dark
            && !v.dark_paper
            && v.tab()
                .rasters
                .keys()
                .any(|k| !k.dark && !k.thumbnail && k.rotation == 90)
    });
}

#[gpui::test]
fn find_focus_wrapping_and_tab_restoration(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    primary(cx, "f");
    cx.simulate_keystrokes("t a r g e t");
    wait(&view, cx, "all occurrences", |v| v.tab().hits.len() == 72);
    assert!(view.read_with(cx, |v, _| v.tool.is_none() && v.popup.is_none()));
    cx.simulate_keystrokes("enter");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.selected), Some(0));
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(view.read_with(cx, |v, _| v.tab().state.selected), Some(71));
    wait(&view, cx, "Find scroll", |v| {
        v.tab().image(24, false).is_some()
    });
    primary(cx, "t");
    view.read_with(cx, |v, _| {
        assert!(v.tab().info.is_none());
        assert!(v.tabs[0].rasters.is_empty());
    });
    cx.simulate_keystrokes("ctrl-tab");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.tab().state.panel, "search");
        assert_eq!(v.search.read(cx).content, "target");
        assert_eq!(v.tab().state.selected, Some(71));
    });
    primary(cx, "f");
    cx.simulate_keystrokes("escape");
    assert_eq!(
        view.read_with(cx, |v, _| v.tab().state.panel.clone()),
        "pages"
    );
}

fn location(view: &Entity<Viewer>, cx: &VisualTestContext, relative: [f32; 2]) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let [x, y] = v.tab().layout.page(1, &v.tab().state).at(relative);
        point(px(x + v.side), px(y + v.top))
    })
}

fn drag(cx: &mut VisualTestContext, a: Point<Pixels>, b: Point<Pixels>) {
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
}

#[gpui::test]
fn mouse_selection_and_drawing_history_follow_the_document(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("p 1 8");
    let a = location(&view, cx, [0.4, 0.15]);
    let b = location(&view, cx, [0.6, 0.25]);
    drag(cx, a, b);
    cx.simulate_keystrokes("x");
    view.read_with(cx, |v, _| {
        let ink = v.tab().edits.as_ref().unwrap().drawings();
        assert_eq!(ink.len(), 1);
        assert_eq!(ink[0].kind, Shape::Pencil);
        assert_eq!(ink[0].color, COLORS[0]);
        assert_eq!(ink[0].width, 2.);
    });
    let centers = view.read_with(cx, |v, _| {
        [0, 5].map(|i| {
            let [x0, y0, x1, y1] = v.tab().text[&1].glyphs[i].rect;
            [(x0 + x1) / 2., (y0 + y1) / 2.]
        })
    });
    let [a, b] = centers.map(|p| location(&view, cx, p));
    drag(cx, a, b);
    primary(cx, "c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "Page 1");
    cx.simulate_keystrokes("shift-y");
    view.read_with(cx, |v, _| {
        let marks = v.tab().edits.as_ref().unwrap().markup();
        assert_eq!(marks[0].style, Style::Highlight(COLORS[3]));
        assert_eq!(marks[0].range, Some(0..6));
    });
    primary(cx, "t");
    cx.simulate_keystrokes("ctrl-shift-tab");
    primary(cx, "f");
    cx.simulate_keystrokes("a");
    primary(cx, "z");
    view.read_with(cx, |v, _| {
        assert_eq!(v.tab().state.query, "");
        assert_eq!(v.tab().edits.as_ref().unwrap().markup().len(), 1);
    });
    cx.simulate_keystrokes("escape");
    primary(cx, "z");
    view.read_with(cx, |v, _| {
        assert!(v.tab().edits.as_ref().unwrap().markup().is_empty());
        assert_eq!(v.tab().edits.as_ref().unwrap().drawings().len(), 1);
    });
    primary(cx, "shift-z");
    assert_eq!(
        view.read_with(cx, |v, _| v.tab().edits.as_ref().unwrap().markup().len()),
        1
    );
}

#[gpui::test]
fn invalid_files_and_canceled_passwords_keep_the_active_pdf(cx: &mut TestAppContext) {
    use mupdf::pdf::{Encryption, PdfDocument, PdfWriteOptions};
    let (dir, view, cx) = mount(cx);
    let original = view.read_with(cx, |v, _| v.tab().id);
    let bad = dir.path().join("invalid.pdf");
    std::fs::write(&bad, b"invalid").unwrap();
    let encrypted = dir.path().join("encrypted.pdf");
    let mut options = PdfWriteOptions::default();
    options
        .set_encryption(Encryption::Aes256)
        .set_owner_password("owner")
        .set_user_password("reader");
    let mut file = std::fs::File::create(&encrypted).unwrap();
    PdfDocument::from_copied_bytes(PDF)
        .unwrap()
        .write_to_with_options(&mut file, options)
        .unwrap();
    drop(file);
    view.update_in(cx, |v, w, cx| v.open_paths(vec![bad, encrypted], w, cx));
    wait(&view, cx, "password prompt", |v| v.modal == Some(false));
    primary(cx, "o");
    assert_eq!(view.read_with(cx, |v, _| v.modal), Some(false));
    cx.simulate_keystrokes("b a d enter");
    wait(&view, cx, "wrong password retry", |v| v.modal == Some(true));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, cx| {
        assert!(v.modal.is_none());
        assert!(v.password.read(cx).content.is_empty());
        assert_eq!(v.tabs.len(), 1);
        assert_eq!(v.tab().id, original);
        assert!(v.tab().image(1, false).is_some());
    });
}

#[gpui::test]
fn palette_width_shapes_and_eraser_on_rotated_paper(cx: &mut TestAppContext) {
    let (_dir, view, cx) = mount(cx);
    cx.simulate_keystrokes("r");
    for (index, expected) in COLORS.iter().enumerate() {
        cx.simulate_keystrokes(&(index + 1).to_string());
        assert_eq!(view.read_with(cx, |v, _| v.color), Some(*expected));
    }
    let a = location(&view, cx, [0.35, 0.15]);
    let b = location(&view, cx, [0.55, 0.35]);
    cx.simulate_keystrokes("2 0");
    drag(cx, a, b);
    cx.simulate_keystrokes("c 4 9");
    drag(cx, a, b);
    let center = view.read_with(cx, |v, _| {
        let drawings = v.tab().edits.as_ref().unwrap().drawings();
        assert_eq!(drawings.len(), 2);
        let (rectangle, circle) = (&drawings[0], &drawings[1]);
        assert_eq!(
            (rectangle.kind, rectangle.color, rectangle.width),
            (Shape::Rectangle, COLORS[1], 8.)
        );
        assert_eq!(
            (circle.kind, circle.color, circle.width),
            (Shape::Circle, COLORS[3], 4.)
        );
        let [a, b] = [circle.points[0], circle.points[1]];
        let [w, h] = v.tab().info.as_ref().unwrap().pages[0];
        assert!(((b[0] - a[0]) * w - (b[1] - a[1]) * h).abs() < 0.001);
        [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
    });
    cx.simulate_keystrokes("shift-r");
    wait(&view, cx, "rotated paper", |v| {
        v.tab()
            .rasters
            .keys()
            .any(|k| k.page == 1 && !k.thumbnail && k.rotation == 90)
    });
    let rotated = location(&view, cx, crate::layout::rotate(center, 90));
    cx.simulate_keystrokes("e");
    view.read_with(cx, |v, _| {
        eprintln!(
            "input {:?} -> {:?} ... {:?} {:?} {:?} {:?} {:?}",
            center,
            rotated,
            v.tab().state,
            v.tab().layout.page(1, &v.tab().state),
            v.top,
            v.side,
            v.tool == Some(crate::viewer::Tool::Erase)
        )
    });
    cx.simulate_click(rotated, Modifiers::none());
    view.read_with(cx, |v, _| {
        let drawings = v.tab().edits.as_ref().unwrap().drawings();
        assert_eq!(drawings.len(), 1);
        assert_eq!(drawings[0].kind, Shape::Rectangle);
    });
    primary(cx, "z");
    assert_eq!(
        view.read_with(cx, |v, _| v.tab().edits.as_ref().unwrap().drawings().len()),
        2
    );
}

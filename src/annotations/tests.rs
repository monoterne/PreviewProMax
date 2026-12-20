use super::*;

fn pencil() -> Drawing {
    Drawing {
        page: 1,
        kind: Shape::Pencil,
        color: COLORS[2],
        width: 4.,
        points: vec![[0.25, 0.25], [0.75, 0.75]],
    }
}

fn highlight(page: usize, range: Range<usize>) -> Markup {
    Markup {
        page,
        style: Style::Highlight(COLORS[3]),
        rects: vec![[0.1, 0.2, 0.8, 0.25]],
        range: Some(range),
        ..Default::default()
    }
}

#[test]
fn overlapping_highlights_replace_only_the_selected_glyphs_in_one_edit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut edits = Annotations::open(&storage, "fills")?;
    let text = PageText {
        glyphs: (0..10)
            .map(|i| {
                let x = (i % 5) as f32 * 0.1;
                let y = (i / 5) as f32 * 0.2;
                crate::pdf::Glyph {
                    ch: 'a',
                    line: i / 5,
                    suppressed: false,
                    space_before: false,
                    rect: [x, y, x + 0.1, y + 0.1],
                }
            })
            .collect(),
        directions: vec![0, 180],
        ..Default::default()
    };
    let yellow = Style::Highlight(COLORS[3]);
    let pink = Style::Highlight(COLORS[4]);
    let mark = |style, range| Markup::from_text(1, style, &text, range);
    let apply = |edits: &mut Annotations, style, range| {
        edits.mark_with_text(vec![mark(style, range)], |_| Some(&text))
    };
    let underline = mark(Style::Underline, 0..10);
    edits.mark(vec![underline.clone()])?;
    assert!(apply(&mut edits, yellow, 0..6)?);
    assert!(apply(&mut edits, yellow, 3..10)?);
    let original = [underline.clone(), mark(yellow, 0..10)];
    assert_eq!(edits.markup(), original);
    assert!(apply(&mut edits, pink, 2..8)?);
    let split = [
        underline,
        mark(yellow, 0..2),
        mark(yellow, 8..10),
        mark(pink, 2..8),
    ];
    assert_eq!(edits.markup(), split);
    assert_eq!(Annotations::open(&storage, "fills")?.markup(), split);
    assert!(edits.undo()?);
    assert_eq!(edits.markup(), original);
    let revision = edits.revision;
    assert!(!apply(&mut edits, yellow, 0..10)?);
    assert!(!apply(&mut edits, yellow, 3..7)?);
    assert_eq!(edits.revision, revision);
    assert!(edits.redo()?);
    assert_eq!(edits.markup(), split);
    assert!(apply(&mut edits, pink, 0..10)?);
    assert_eq!(edits.markup(), [original[0].clone(), mark(pink, 0..10)]);
    Ok(())
}

#[test]
fn edits_in_both_layers_share_a_history_and_preserve_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut a = Annotations::open(&storage, "a")?;
    let mut b = Annotations::open(&storage, "b")?;
    a.draw(pencil())?;
    let marks = vec![highlight(1, 0..3), highlight(1, 3..6), highlight(2, 0..3)];
    a.mark(marks.clone())?;
    b.draw(pencil())?;
    assert!(!a.sync()?);
    assert!(a.remove(&[highlight(1, 0..3), highlight(2, 2..4)])?);
    assert_eq!(a.markup(), &marks[1..2]);
    assert!(a.undo()?);
    assert_eq!(a.markup(), marks);
    assert!(a.undo()?);
    assert!(a.markup().is_empty());
    assert!(a.undo()?);
    assert!(a.drawings().is_empty());
    assert!(a.redo()?);
    assert_eq!(a.drawings(), &[pencil()]);
    a.mark(vec![Markup {
        style: Style::Strike,
        ..highlight(2, 1..2)
    }])?;
    assert!(!a.can_redo());
    assert_eq!(b.drawings(), &[pencil()]);
    let reopened = Storage::isolated(dir.path().into())?;
    let restored = Annotations::open(&reopened, "a")?;
    assert!(!restored.can_undo());
    assert_eq!(restored.markup(), a.markup());
    assert_eq!(restored.drawings(), a.drawings());
    Ok(())
}

#[test]
fn a_late_import_or_skip_never_replaces_another_windows_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let old = Layers {
        drawings: vec![pencil()],
        ..Default::default()
    };
    old.save_copy(&storage, "prefix")?;
    let mut current = Annotations::open(&storage, "digest")?;
    current.mark(vec![highlight(1, 0..3)])?;
    assert!(old.save_copy(&storage, "digest").is_err());
    assert!(Layers::default().save_copy(&storage, "digest").is_err());
    assert!(storage.legacy_edits("digest", Some("prefix"))?.is_none());
    assert_eq!(
        Annotations::open(&storage, "digest")?.markup(),
        current.markup()
    );
    assert_eq!(
        Annotations::open(&storage, "prefix")?.drawings(),
        &[pencil()]
    );
    Ok(())
}

#[test]
fn stale_history_and_stale_writes_cannot_replace_another_windows_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut a = Annotations::open(&storage, "shared")?;
    let mut b = Annotations::open(&storage, "shared")?;
    a.draw(pencil())?;
    b.mark(vec![highlight(1, 1..4)])?;
    assert!(storage.write_edits("shared", 1, "{}").is_err());
    assert!(!a.undo()?);
    assert!(!a.can_redo());
    assert_eq!(a.drawings(), b.drawings());
    assert_eq!(a.markup(), b.markup());
    assert!(b.undo()?);
    a.draw(pencil())?;
    assert!(!b.redo()?);
    assert_eq!(b.drawings().len(), 2);
    Ok(())
}

#[test]
fn erases_the_topmost_shape_then_the_underlying_line() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut a = Annotations::open(&storage, "shapes")?;
    let size = [800., 600.];
    for kind in [Shape::Pencil, Shape::Rectangle, Shape::Circle] {
        a.draw(Drawing { kind, ..pencil() })?;
    }
    assert!(!a.erase(2, [0.5, 0.5], size)?);
    assert!(a.erase(1, [0.25, 0.25], size)?);
    assert_eq!(a.drawings()[1].kind, Shape::Circle);
    assert!(a.undo()?);
    assert_eq!(a.drawings()[1].kind, Shape::Rectangle);
    assert!(a.erase(1, [0.5, 0.5], size)?);
    assert!(a.erase(1, [0.5, 0.5], size)?);
    assert!(!a.erase(1, [0.4, 0.6], size)?);
    assert!(a.erase(1, [0.5, 0.51], size)?);
    assert!(a.drawings().is_empty());
    Ok(())
}

#[test]
fn undo_is_bounded_and_invalid_edits_are_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut a = Annotations::open(&storage, "bounded")?;
    assert!(
        a.draw(Drawing {
            points: vec![[f32::NAN, 1.]],
            ..pencil()
        })
        .is_err()
    );
    assert!(!a.can_undo());
    for _ in 0..=HISTORY_LIMIT {
        a.draw(pencil())?;
    }
    for _ in 0..HISTORY_LIMIT {
        assert!(a.undo()?);
    }
    assert!(!a.undo()?);
    assert_eq!(a.drawings(), &[pencil()]);
    Ok(())
}

#[test]
fn single_clicks_make_pencil_dots_and_skip_zero_area_shapes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut edits = Annotations::open(&storage, "dots")?;
    for kind in [Shape::Rectangle, Shape::Circle, Shape::Pencil] {
        let added = edits.draw(Drawing {
            kind,
            points: vec![[0.25, 0.25], [0.2501, 0.25]],
            ..pencil()
        })?;
        assert_eq!(added, kind == Shape::Pencil);
    }
    assert_eq!(edits.drawings()[0].points.len(), 1);
    Ok(())
}

#[test]
fn removal_checks_the_original_rectangles_before_copying_matches() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let storage = Storage::isolated(dir.path().into())?;
    let mut edits = Annotations::open(&storage, "marks")?;
    let marks = vec![highlight(1, 0..5), highlight(2, 0..4), highlight(3, 0..7)];
    edits.mark(marks.clone())?;
    let buffers: Vec<_> = edits.markup().iter().map(|m| m.rects.as_ptr()).collect();
    assert!(edits.remove_matching(|mark| {
        assert_eq!(mark.rects.as_ptr(), buffers[mark.page - 1]);
        mark.page == 2
    })?);
    assert_eq!(edits.markup().len(), 2);
    assert!(edits.undo()?);
    assert_eq!(edits.markup(), marks);
    Ok(())
}

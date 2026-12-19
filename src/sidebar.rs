use crate::{
    chrome::{Theme, selection_spring},
    i18n::{plural, tr},
    layout::thumbnail,
    pages::scrollbar,
    pdf::{Hit, Outline},
    viewer::{PageImages, Tab, Viewer},
};
use gpui::{prelude::*, *};

const TABS: [&str; 3] = ["pages", "find", "contents"];
const PAGES_TOP: f32 = 87.;
const RESULTS_TOP: f32 = 158.;
const OUTLINE_TOP: f32 = 48.;
// Card padding, border, page number and spacing below the thumbnail.
const CARD_EXTRA: f32 = 43.;
const CARD_GAP: f32 = 8.;

fn panel(tab: &Tab) -> &'static str {
    match tab.state.panel.as_str() {
        "find" | "search" => "find",
        "contents" | "outline" => "contents",
        _ => "pages",
    }
}

#[derive(Clone, Copy)]
struct Row {
    y: f32,
    h: f32,
}

fn bottom(rows: &[Row]) -> f32 {
    rows.last().map_or(0., |r| r.y + r.h)
}

// Page sizes are fixed for the lifetime of an open document. Opposite
// rotations share a layout, so turning a page just swaps the active index.
#[derive(Default)]
pub struct ThumbnailRows([Vec<Row>; 2]);

impl ThumbnailRows {
    pub fn new(pages: &[[f32; 2]]) -> Self {
        Self([0, 90].map(|rotation| {
            let mut y = 4_f64;
            pages
                .iter()
                .map(|&size| {
                    let h = thumbnail(size, rotation)[1] + CARD_EXTRA;
                    let row = Row { y: y as f32, h };
                    y += f64::from(h + CARD_GAP);
                    row
                })
                .collect()
        }))
    }
}

fn page_rows(tab: &Tab) -> &[Row] {
    &tab.thumbnail_rows.0[usize::from(!tab.state.rotation.is_multiple_of(180))]
}

// Painting and prefetching share the same clamp after a rotation or restore.
// Only compute image sizes for the visible cards plus the prefetch margin.
fn page_cards(
    tab: &Tab,
    height: f32,
    margin: f32,
) -> impl Iterator<Item = (usize, [f32; 2], f32)> + '_ {
    let rows = page_rows(tab);
    let view = height - PAGES_TOP;
    let top = tab
        .state
        .thumbnail_top
        .clamp(0., (bottom(rows) + 16. - view).max(0.));
    let pages = tab
        .info
        .as_ref()
        .map(|info| info.pages.as_slice())
        .unwrap_or_default();
    visible(rows, top - margin, view + margin * 2.).map(move |i| {
        (
            i + 1,
            thumbnail(pages[i], tab.state.rotation),
            rows[i].y - top,
        )
    })
}

pub fn thumbnails(tab: &Tab, height: f32) -> Vec<(usize, f32)> {
    if !tab.state.sidebar || panel(tab) != "pages" {
        return vec![];
    }
    page_cards(tab, height, 180.)
        .map(|(page, size, _)| (page, size[0]))
        .collect()
}

// Index both line-wrap thresholds when a search finishes, including the
// narrower sidebar. Accumulate in integers so very long lists don't drift.
#[derive(Default)]
pub struct HitRows {
    rows: [Vec<Row>; 2],
}

impl HitRows {
    pub fn bytes(&self) -> usize {
        self.rows
            .iter()
            .map(|rows| rows.capacity() * size_of::<Row>())
            .sum()
    }

    pub fn rebuild(&mut self, hits: &[Hit]) {
        self.rows = std::array::from_fn(|_| Vec::with_capacity(hits.len()));
        let mut offsets = [4usize; 2];
        for hit in hits {
            for (i, two_lines) in [64, 50].into_iter().enumerate() {
                let h = if hit.snippet.len() > two_lines {
                    99
                } else {
                    81
                };
                self.rows[i].push(Row {
                    y: offsets[i] as f32,
                    h: h as f32,
                });
                offsets[i] += h;
            }
        }
    }
}

fn results_width(tab: &Tab) -> f32 {
    tab.state.results_view.map_or(224., |[width, _]| width)
}

fn hit_rows(tab: &Tab) -> &[Row] {
    &tab.hit_rows.rows[usize::from(results_width(tab) <= 200.)]
}

// Remap the first visible snippet when the sidebar changes width. A manual
// scroll away from the selection must survive the change, too.
pub(crate) fn resize_results(tab: &mut Tab, width: f32, height: f32) {
    if tab.hits.is_empty() {
        tab.state.results_view = None;
        tab.state.results_top = 0.;
        return;
    }
    let view = (height - RESULTS_TOP).max(0.);
    if tab.state.results_view == Some([width, view]) {
        return;
    }
    let old_height = tab.state.results_view.map_or(0., |[_, h]| h);
    let old = hit_rows(tab);
    let top = tab.state.results_top;
    let shown = visible(old, top, old_height);
    let anchor = old.get(shown.start).map(|row| top - row.y);
    let selected = tab.state.selected.filter(|i| shown.contains(i));
    tab.state.results_view = Some([width, view]);
    let rows = hit_rows(tab);
    let mut top = match anchor {
        Some(offset) if old_height > 0. => rows[shown.start].y + offset,
        _ => top,
    };
    if let Some(i) = selected {
        let row = rows[i];
        reveal_row(&mut top, row.y, row.h, view);
    }
    tab.state.results_top = top.clamp(0., (bottom(rows) + 16. - view).max(0.));
}

fn visible(rows: &[Row], top: f32, height: f32) -> std::ops::Range<usize> {
    rows.partition_point(|r| r.y + r.h <= top)..rows.partition_point(|r| r.y < top + height)
}

fn reveal_row(top: &mut f32, y: f32, h: f32, view: f32) {
    if y < *top + 8. {
        *top = (y - 8.).max(0.);
    } else if y + h > *top + view - 8. {
        *top = (y + h - view + 8.).min(y).max(0.);
    }
}

pub fn reveal_thumbnail(tab: &mut Tab, height: f32) {
    if tab.state.sidebar && panel(tab) == "pages" {
        reveal(tab, height);
    }
}

pub fn reveal(tab: &mut Tab, height: f32) {
    let active = panel(tab);
    let row = match active {
        "pages" => page_rows(tab).get(tab.state.page.saturating_sub(1)),
        "find" => tab.state.selected.and_then(|i| hit_rows(tab).get(i)),
        _ => None,
    };
    if let Some(&Row { y, h }) = row {
        if active == "find" {
            // Until Find renders again the rows still wrap at the old width,
            // but this scroll uses the new height.
            resize_results(tab, results_width(tab), height);
        }
        let view = height - offset(tab);
        reveal_row(scroll_top(tab), y, h, view);
    }
}

fn action(id: impl Into<ElementId>, name: impl Into<SharedString>, theme: &Theme) -> Stateful<Div> {
    let accent = rgb(theme.accent);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .focusable()
        .tab_stop(true)
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |style| style.border_color(accent))
}

fn offset(tab: &Tab) -> f32 {
    match panel(tab) {
        "pages" => PAGES_TOP,
        "find" => RESULTS_TOP,
        _ => OUTLINE_TOP,
    }
}

fn scroll_top(tab: &mut Tab) -> &mut f32 {
    match panel(tab) {
        "pages" => &mut tab.state.thumbnail_top,
        "find" => &mut tab.state.results_top,
        _ => &mut tab.outline_top,
    }
}

// One focus handle travels with the destination button, even when it didn't
// exist in the previous frame. Only the visible buttons have GPUI elements.
struct Navigation {
    focus: FocusHandle,
    index: usize,
    scrollbar: Entity<scrollbar::State>,
}

fn keyboard_rows(tab: &Tab, width: f32) -> std::borrow::Cow<'_, [Row]> {
    match panel(tab) {
        "find" => hit_rows(tab).into(),
        "pages" => page_rows(tab).into(),
        _ => {
            let mut rows = Vec::new();
            outline_rows(tab, width, |chapter| {
                if !chapter.item.children.is_empty() {
                    rows.push(chapter.bounds);
                }
                rows.push(chapter.bounds);
            });
            rows.into()
        }
    }
}

fn row_action(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    theme: &Theme,
    index: usize,
    nav: &Entity<Navigation>,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    let mut button = action(id, name, theme);
    if nav.read(cx).index == index {
        button = button.track_focus(&nav.read(cx).focus);
    }
    let nav = nav.clone();
    button.on_key_down(cx.listener(move |view, e: &KeyDownEvent, w, cx| {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if m.control
            || m.platform
            || m.alt
            || (m.shift && key != "tab")
            || !matches!(
                key,
                "tab" | "up" | "down" | "home" | "end" | "pageup" | "pagedown"
            )
        {
            return;
        }
        let viewport = view.view[1] - offset(view.tab());
        let rows = keyboard_rows(view.tab(), view.side);
        let Some(row) = rows.get(index) else { return };
        let last = rows.len() - 1;
        let next = match key {
            // At either end, let the window continue its normal Tab order.
            "tab" if (m.shift && index == 0) || (!m.shift && index == last) => return,
            "home" => 0,
            "end" => last,
            "pageup" => rows
                .partition_point(|r| r.y < row.y - viewport)
                .min(index.saturating_sub(1)),
            "pagedown" => rows
                .partition_point(|r| r.y < row.y + viewport)
                .max(index + 1)
                .min(last),
            "up" => index.saturating_sub(1),
            "tab" if m.shift => index - 1,
            _ => (index + 1).min(last),
        };
        cx.stop_propagation();
        let Row { y, h } = rows[next];
        let shift = if matches!(key, "pageup" | "pagedown") {
            y - row.y
        } else {
            0.
        };
        let max = (rows[last].y + rows[last].h + 16. - viewport).max(0.);
        let top = scroll_top(view.tab_mut());
        *top = (*top + shift).clamp(0., max);
        reveal_row(top, y, h, viewport);
        nav.update(cx, |state, cx| {
            state.index = next;
            w.focus(&state.focus, cx);
        });
        view.changed(cx);
    }))
}

fn scroll_area(
    tab: &Tab,
    height: f32,
    bottom: f32,
    nav: &Entity<Navigation>,
    theme: &Theme,
    rows: impl IntoIterator<Item = impl IntoElement>,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    let name = panel(tab);
    let offset = offset(tab);
    let view = height - offset;
    let max = (bottom + 16. - view).max(0.);
    let body = div()
        .id(("sidebar-body", offset as usize))
        .role(Role::TabPanel)
        .focusable()
        .tab_stop(false)
        .aria_label(tr(name))
        .absolute()
        .top(px(offset))
        .bottom_0()
        .left_0()
        .right_0()
        .overflow_hidden()
        .children(rows)
        .on_key_down(|e, _, cx| {
            // Space activates the focused button on key-up. Don't scroll the PDF too.
            if e.keystroke.key == "space" {
                cx.stop_propagation();
            }
        })
        .on_scroll(cx.listener(move |view, event: &ScrollEvent, _, cx| {
            cx.stop_propagation();
            let delta = f32::from(event.delta.pixel_delta(px(36.)).y);
            let top = scroll_top(view.tab_mut());
            *top = (top.min(max) - delta).clamp(0., max);
            view.changed(cx);
        }));
    if max == 0. || view <= 0. {
        return body;
    }
    let top = match name {
        "pages" => tab.state.thumbnail_top,
        "find" => tab.state.results_top,
        _ => tab.outline_top,
    }
    .clamp(0., max);
    let bar = scrollbar::Scrollbar {
        axis: Axis::Vertical,
        viewport: view,
        max,
        position: top,
        inset: offset,
        corner: 0.,
    };
    body.child(bar.render(
        theme,
        nav.read(cx).scrollbar.clone(),
        cx,
        |viewer, top, cx| {
            *scroll_top(viewer.tab_mut()) = top;
            viewer.changed(cx);
        },
    ))
}

fn page_panel(
    tab: &Tab,
    width: f32,
    height: f32,
    dark_paper: bool,
    theme: &Theme,
    nav: &Entity<Navigation>,
    cx: &mut Context<Viewer>,
) -> Div {
    let bottom = bottom(page_rows(tab));
    let mut cards = Vec::new();
    let hover = rgb(theme.hover);
    for (page, [w, h], y) in page_cards(tab, height, 0.) {
        let current = page == tab.state.page;
        let mut paper = div()
            .w(px(w + 2.))
            .h(px(h + 2.))
            .flex_none()
            .bg(PageImages::background(dark_paper))
            .shadow(theme.control_shadow())
            .overflow_hidden()
            .border_1()
            .border_color(rgb(theme.border));
        if let Some(image) = tab.image(page, true) {
            paper = paper.child(image.render(dark_paper, ObjectFit::Contain));
        } else {
            paper = paper.flex().items_center().justify_center().child(
                div().flex().flex_col().gap(px(12.)).children(
                    (0..4).map(|_| div().w(px(w * 0.65)).h(px(2.)).bg(rgb(theme.border))),
                ),
            );
        }
        cards.push(
            row_action(
                ("thumbnail", page),
                tr("page").replace("{page}", &page.to_string()),
                theme,
                page - 1,
                nav,
                cx,
            )
            .aria_selected(current)
            .absolute()
            .left(px((width - 1. - 164.) / 2.))
            .top(px(y))
            .w(px(164.))
            .h(px(h + CARD_EXTRA))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .p(px(8.))
            .rounded(px(12.))
            .text_color(rgb(theme.muted))
            .when(current, |el| {
                el.bg(rgb(theme.soft))
                    .border_color(rgb(theme.accent))
                    .text_color(rgb(theme.accent))
            })
            .when(!current, |el| el.hover(move |s| s.bg(hover)))
            .child(paper)
            .child(page.to_string())
            .on_click(cx.listener(move |view, event: &ClickEvent, w, cx| {
                if event.is_keyboard() {
                    view.jump(page, None, cx);
                } else {
                    view.go(page, None, w, cx);
                }
            })),
        );
    }
    let count = tab.info.as_ref().map_or(0, |info| info.pages.len());
    div()
        .size_full()
        .child(
            div()
                .absolute()
                .left(px(16.))
                .top(px(64.))
                .text_color(rgb(theme.muted))
                .child(plural("pageCount", count)),
        )
        .child(scroll_area(tab, height, bottom, nav, theme, cards, cx))
}

fn status(tab: &Tab) -> String {
    if tab.search_error {
        tr("unableToSearchDocument").into()
    } else if tab.searching {
        tr("searching").into()
    } else if tab.hits.is_empty() {
        tr(if tab.state.query.trim().is_empty() {
            "enterSearchText"
        } else {
            "noMatches"
        })
        .into()
    } else if let Some(index) = tab.state.selected {
        tr("selectedMatch")
            .replace("{current}", &(index + 1).to_string())
            .replace("{total}", &tab.hits.len().to_string())
    } else {
        plural("matchCount", tab.hits.len())
    }
}

fn results(
    tab: &Tab,
    height: f32,
    theme: &Theme,
    nav: &Entity<Navigation>,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    let positions = hit_rows(tab);
    let bottom = bottom(positions);
    let top = tab
        .state
        .results_top
        .min((bottom + 16. - (height - RESULTS_TOP)).max(0.));
    let mut rows = Vec::new();
    let hover = rgb(theme.hover);
    for index in visible(positions, top, height - RESULTS_TOP) {
        let Row { y, h } = positions[index];
        let hit = &tab.hits[index];
        let current = tab.state.selected == Some(index);
        let label = tr("pageMatch")
            .replace("{page}", &hit.page.to_string())
            .replace("{match}", &hit.occurrence.to_string());
        let snippet = StyledText::new(hit.snippet.clone()).with_highlights([(
            hit.matched.clone(),
            HighlightStyle {
                color: Some(rgb(theme.text).into()),
                background_color: Some(rgba(0xffc13961).into()),
                ..Default::default()
            },
        )]);
        rows.push(
            row_action(("result", index), label.clone(), theme, index, nav, cx)
                .aria_description(hit.snippet.clone())
                .aria_selected(current)
                .absolute()
                .top(px(y - top))
                .left(px(8.))
                .right(px(8.))
                .h(px(h))
                .rounded(px(12.))
                .overflow_hidden()
                .py(px(12.))
                .px(px(8.))
                .when(current, |el| {
                    el.bg(rgb(theme.soft)).border_color(rgb(theme.strong))
                })
                .when(!current, |el| el.hover(move |s| s.bg(hover)))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(current, |el| el.text_color(rgb(theme.accent)))
                        .child(label),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .line_height(px(18.))
                        .line_clamp(if h > 81. { 3 } else { 2 })
                        .text_color(rgb(theme.muted))
                        .child(snippet),
                )
                .on_click(cx.listener(move |view, event: &ClickEvent, w, cx| {
                    if !event.is_keyboard() {
                        w.focus(&view.focus, cx);
                    }
                    view.select_hit(index, w, cx);
                })),
        );
    }
    scroll_area(tab, height, bottom, nav, theme, rows, cx)
}

fn toggle_outline(tab: &mut Tab, path: &[usize]) {
    let Some(info) = &mut tab.info else { return };
    let mut list = &mut info.outline;
    for (depth, &index) in path.iter().enumerate() {
        let Some(item) = list.get_mut(index) else {
            return;
        };
        if depth + 1 == path.len() {
            item.open = !item.open;
        }
        list = &mut item.children;
    }
}

fn visit_outline(
    items: &[Outline],
    path: &mut Vec<usize>,
    visit: &mut impl FnMut(&Outline, &[usize]),
) {
    for (index, item) in items.iter().enumerate() {
        path.push(index);
        visit(item, path);
        if item.open {
            visit_outline(&item.children, path, visit);
        }
        path.pop();
    }
}

struct Chapter<'a> {
    item: &'a Outline,
    path: &'a [usize],
    name: &'a str,
    indent: f32,
    lines: usize,
    bounds: Row,
    index: usize,
}

fn outline_rows(tab: &Tab, width: f32, mut visit: impl FnMut(Chapter<'_>)) -> f32 {
    let Some(info) = &tab.info else { return 0. };
    let mut y = 8.;
    let mut index = 0;
    visit_outline(&info.outline, &mut vec![], &mut |item, path| {
        let expandable = !item.children.is_empty();
        let name = if item.title.is_empty() {
            tr("untitled")
        } else {
            &item.title
        };
        let indent = (8. + (path.len() - 1) as f32 * 16.).min(width - 112.);
        let available = width - indent - 25. - if expandable { 24. } else { 0. };
        let lines = ((name.chars().count() as f32 * 6.5 / available).ceil() as usize).clamp(1, 3);
        let h = 16. + lines as f32 * 16.;
        visit(Chapter {
            item,
            path,
            name,
            indent,
            lines,
            bounds: Row { y, h },
            index,
        });
        y += h;
        index += 1 + usize::from(expandable);
    });
    y
}

fn contents_message(tab: &Tab) -> Option<&'static str> {
    match &tab.info {
        None => Some("openToSeeContents"),
        Some(info) if info.outline_error => Some("unableToReadContents"),
        Some(info) if info.outline.is_empty() => Some("noContents"),
        Some(_) => None,
    }
}

fn contents(
    tab: &mut Tab,
    width: f32,
    height: f32,
    theme: &Theme,
    nav: &Entity<Navigation>,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    if let Some(label) = contents_message(tab) {
        return scroll_area(tab, height, 0., nav, theme, [tr(label)], cx).p(px(8.));
    }
    if tab.outline_top > 0. {
        let bottom = outline_rows(tab, width, |_| {});
        tab.outline_top = tab
            .outline_top
            .min((bottom + 16. - (height - OUTLINE_TOP)).max(0.));
    }
    let top = tab.outline_top;
    let hover = rgb(theme.hover);
    let mut rows = Vec::new();
    let bottom = outline_rows(tab, width, |chapter| {
        let Chapter {
            item,
            path,
            name,
            indent,
            lines,
            bounds: Row { y: row_top, h },
            index,
        } = chapter;
        let expandable = !item.children.is_empty();
        if row_top + h < top || row_top > top + height - OUTLINE_TOP {
            return;
        }
        let mut row = div()
            .absolute()
            .left(px(indent))
            .right(px(8.))
            .top(px(row_top - top))
            .h(px(h))
            .flex()
            .items_center();
        if expandable {
            let path = path.to_vec();
            let label = tr(if item.open {
                "collapseOutline"
            } else {
                "expandOutline"
            })
            .replace("{name}", name);
            row = row.child(
                row_action(("expand", index), label, theme, index, nav, cx)
                    .w(px(24.))
                    .h(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(theme.muted))
                    .rounded_full()
                    .hover(move |s| s.bg(hover))
                    .aria_expanded(item.open)
                    .child(if item.open { "▾" } else { "▸" })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let tab = view.tab_mut();
                        toggle_outline(tab, &path);
                        view.changed(cx);
                    })),
            );
        }
        let position = item.position;
        let index = index + usize::from(expandable);
        let label = row_action(("outline", index), name.to_owned(), theme, index, nav, cx)
            .flex_1()
            .min_w_0()
            .rounded(px(8.))
            .p(px(7.))
            .line_height(px(16.))
            .line_clamp(lines)
            .text_size(px(13.))
            .child(name.to_owned())
            .when_some(item.page, |el, page| {
                el.hover(move |s| s.bg(hover)).on_click(cx.listener(
                    move |view, event: &ClickEvent, w, cx| {
                        if event.is_keyboard() {
                            view.jump(page, position, cx);
                        } else {
                            view.go(page, position, w, cx);
                        }
                    },
                ))
            })
            .when(item.page.is_none(), |el| el.role(Role::Label).opacity(0.4));
        rows.push(row.child(label));
    });
    scroll_area(tab, height, bottom, nav, theme, rows, cx)
}

impl Viewer {
    fn search_panel(
        &self,
        height: f32,
        theme: &Theme,
        navigation: &Entity<Navigation>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tab = self.tab();
        let input = self.search.read(cx);
        let focused = input.focus_handle.is_focused(w);
        let handle = input.focus_handle.clone();
        let field = div()
            .absolute()
            .left(px(12.))
            .right(px(12.))
            .top(px(87.))
            .h(px(36.))
            .id("find-input")
            .role(Role::SearchInput)
            .aria_label(tr("findInDocument"))
            .flex()
            .items_center()
            .px(px(12.))
            .gap(px(4.))
            .rounded_full()
            .border_1()
            .border_color(rgb(if focused { theme.accent } else { theme.strong }))
            .bg(rgb(theme.panel))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .when(!input.content.is_empty(), |el| {
                el.child(
                    action("clear-find", tr("clearFind"), theme)
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(14.))
                        .rounded_full()
                        .text_size(px(11.))
                        .line_height(px(12.))
                        .bg(rgb(theme.muted))
                        .text_color(rgb(theme.panel))
                        .child("×")
                        .on_click(cx.listener(|view, _, w, cx| view.command("clearFind", w, cx))),
                )
            })
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&handle, cx));
        let nav = div()
            .absolute()
            .top(px(123.))
            .left(px(12.))
            .right(px(8.))
            .h(px(35.))
            .flex()
            .items_center()
            .text_color(rgb(theme.muted))
            .child(
                div()
                    .id("find-status")
                    .role(Role::Status)
                    .flex_1()
                    .min_w_0()
                    .line_clamp(2)
                    .child(status(tab)),
            )
            .children(
                [("previousMatch", "↑"), ("nextMatch", "↓")].map(|(name, arrow)| {
                    crate::chrome::action(name, name, *theme, !tab.hits.is_empty(), w, cx)
                        .size(px(32.))
                        .rounded_full()
                        .flex_shrink_0()
                        .text_color(rgb(theme.muted))
                        .text_size(px(13.))
                        .child(arrow)
                }),
            );
        div()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top(px(64.))
                    .left(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("findInDocument")),
            )
            .when(focused, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .top(px(83.))
                        .h(px(44.))
                        .rounded_full()
                        .border_2()
                        .border_color(rgb(theme.accent)),
                )
            })
            .child(field)
            .child(nav)
            .child(results(tab, height, theme, navigation, cx))
    }

    pub fn sidebar(
        &mut self,
        width: f32,
        height: f32,
        theme: Theme,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = panel(self.tab());
        // A restored search has a scroll position before it has any rows.
        if active == "find" && !self.tab().searching {
            resize_results(self.tab_mut(), width, height);
        }
        let tab = self.tab();
        let text = rgb(theme.text);
        let tabs = div()
            .id("sidebar-tabs")
            .role(Role::TabList)
            .aria_label(tr("sidebarView"))
            .absolute()
            .left(px(12.))
            .right(px(12.))
            .top(px(12.))
            .h(px(36.))
            .flex()
            .gap(px(4.))
            .p(px(4.))
            .rounded_full()
            .bg(rgb(theme.hover))
            .when(theme.motion, |tabs| {
                // Only the backing pill moves. The labels, focus ring and
                // pointer targets stay at the three fixed segment positions.
                let index = TABS.iter().position(|&name| name == active).unwrap();
                let inner = width - 1. - 2. * (12. + 4.);
                let step = (inner + 4.) / TABS.len() as f32;
                let pill = div()
                    .absolute()
                    .top(px(4.))
                    .h(px(28.))
                    .w(px(step - 4.))
                    .rounded_full()
                    .bg(rgb(theme.panel))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .shadow(theme.control_shadow());
                tabs.child(pill.with_spring(
                    "sidebar-selection",
                    selection_spring(index as f32),
                    move |pill, position| pill.left(px(4. + position * step)),
                ))
            })
            .children(TABS.into_iter().enumerate().map(|(i, name)| {
                let current = name == active;
                // The selected tab keeps the same focus handle across arrow-key changes.
                let id = if current { "sidebar-active" } else { name };
                action(id, tr(name), &theme)
                    .tooltip(crate::chrome::tooltip(name, tr(name), theme))
                    .role(Role::Tab)
                    .aria_selected(current)
                    .tab_stop(current)
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .font_weight(FontWeight::MEDIUM)
                    .rounded_full()
                    .text_color(rgb(theme.muted))
                    .hover(move |s| s.text_color(text))
                    .when(current, |el| el.text_color(text))
                    .when(current && !theme.motion, |el| {
                        el.bg(rgb(theme.panel))
                            .border_color(rgb(theme.border))
                            .shadow(theme.control_shadow())
                    })
                    .child(tr(name))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, w, cx| {
                        let next = match event.keystroke.key.as_str() {
                            "left" => (i + 2) % 3,
                            "right" => (i + 1) % 3,
                            "home" => 0,
                            "end" => 2,
                            _ => return,
                        };
                        cx.stop_propagation();
                        let focus = w.focused(cx);
                        view.command(TABS[next], w, cx);
                        if let Some(focus) = focus {
                            w.focus(&focus, cx);
                        }
                    }))
                    .on_click(cx.listener(move |view, _, w, cx| view.command(name, w, cx)))
            }));
        let scrollbar = w.use_keyed_state("sidebar-scroll", cx, |_, _| scrollbar::State::default());
        let nav = w.use_keyed_state((active, tab.id as usize), cx, |_, cx| Navigation {
            focus: cx.focus_handle().tab_stop(true),
            index: 0,
            scrollbar,
        });
        let panel = match active {
            "find" => self
                .search_panel(height, &theme, &nav, w, cx)
                .into_any_element(),
            "contents" => {
                contents(self.tab_mut(), width, height, &theme, &nav, cx).into_any_element()
            }
            _ => {
                page_panel(tab, width, height, self.dark_paper, &theme, &nav, cx).into_any_element()
            }
        };
        div()
            .id("sidebar")
            .role(Role::Navigation)
            .aria_label(tr("documentNavigation"))
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .bg(rgb(theme.subtle))
            .border_r_1()
            .border_color(rgb(theme.border))
            .text_size(px(12.))
            .line_height(px(15.))
            .text_color(text)
            .child(tabs)
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Hit, Outline, Tab, reveal, thumbnails, toggle_outline, visit_outline};
    use crate::pdf::Info;

    fn tab() -> Tab {
        let pages = [[612., 792.], [500., 792.]].repeat(120);
        Tab {
            thumbnail_rows: super::ThumbnailRows::new(&pages),
            info: Some(Info {
                pages,
                fingerprint: String::new(),
                legacy_fingerprint: None,
                outline: vec![],
                outline_error: false,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn contents_distinguishes_empty_and_unreadable_outlines() {
        let mut tab = tab();
        assert_eq!(super::contents_message(&tab), Some("noContents"));
        tab.info.as_mut().unwrap().outline_error = true;
        assert_eq!(super::contents_message(&tab), Some("unableToReadContents"));
        tab.info = None;
        assert_eq!(super::contents_message(&tab), Some("openToSeeContents"));
    }

    #[test]
    fn only_nearby_thumbnails_are_requested() {
        let mut tab = tab();
        let top = thumbnails(&tab, 660.);
        assert_eq!(top[0], (1, 124.));
        assert!(top[1].1 < 124.);
        assert!(top.len() < 6);
        tab.state.page = 240;
        reveal(&mut tab, 660.);
        assert_eq!(thumbnails(&tab, 660.).last().unwrap().0, 240);
        tab.state.rotation = 90;
        let rotated = thumbnails(&tab, 660.);
        let &(page, width) = rotated.last().unwrap();
        assert_eq!(page, 240);
        assert!((width - 124.).abs() < 0.001);
        assert!(rotated.len() < 8);
        tab.state.sidebar = false;
        assert!(thumbnails(&tab, 660.).is_empty());
    }

    #[test]
    fn deep_thumbnail_reveal_paints_only_prefetched_cards_at_every_rotation() {
        let mut tab = tab();
        let pages = &mut tab.info.as_mut().unwrap().pages;
        *pages = [[612., 792.], [380., 900.], [750., 480.], [300., 300.]].repeat(2_500);
        tab.thumbnail_rows = super::ThumbnailRows::new(pages);
        tab.state.page = 9_998;
        for rotation in [0, 90, 180, 270] {
            tab.state.rotation = rotation;
            reveal(&mut tab, 660.);
            let rows = super::keyboard_rows(&tab, 200.);
            assert!(matches!(rows, std::borrow::Cow::Borrowed(_)));
            assert_eq!(rows.len(), 10_000);
            let requested = thumbnails(&tab, 660.);
            let painted: Vec<_> = super::page_cards(&tab, 660., 0.).collect();
            assert!(painted.len() < 8 && requested.len() < 12);
            assert!(
                painted
                    .iter()
                    .all(|&(i, [w, _], _)| requested.contains(&(i, w)))
            );
            let (_, [_, h], y) = painted.iter().find(|row| row.0 == tab.state.page).unwrap();
            assert!(*y >= 0. && y + h + super::CARD_EXTRA <= 660. - super::PAGES_TOP);
        }
    }

    fn hit(page: usize) -> Hit {
        Hit {
            page,
            occurrence: 1,
            range: 0..1,
            snippet: "a".repeat(55),
            matched: 0..1,
            rects: vec![],
        }
    }

    #[test]
    fn wrapped_results_scroll_independently_of_pages() {
        let mut tab = tab();
        tab.state.panel = "search".into();
        tab.state.thumbnail_top = 250.;
        tab.set_hits(vec![hit(1); 100]);
        tab.state.selected = Some(99);
        reveal(&mut tab, 500.);
        assert!(tab.state.results_top > 7500.);
        tab.state.selected = Some(0);
        reveal(&mut tab, 500.);
        assert_eq!(tab.state.results_top, 0.);
        assert_eq!(tab.state.thumbnail_top, 250.);
        assert!(thumbnails(&tab, 500.).is_empty());
    }

    #[test]
    fn find_index_handles_both_widths_and_deep_results() {
        let mut tab = tab();
        tab.set_hits(vec![hit(1); 10_000]);
        for (width, h) in [(200., 99.), (224., 81.)] {
            super::resize_results(&mut tab, width, 760.);
            let rows = super::hit_rows(&tab);
            assert_eq!(rows[9_999].y, 4. + 9_999. * h);
            assert_eq!(super::visible(rows, rows[9_991].y, 3. * h), 9_991..9_994);
        }
    }

    #[gpui::test]
    fn resizing_find_retains_visible_matches_and_independent_scroll(cx: &mut gpui::TestAppContext) {
        use gpui::{px, size};
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        view.update_in(cx, |v, w, cx| {
            let t = v.tab_mut();
            t.state.panel = "search".into();
            t.set_hits((0..72).map(|i| hit(i / 3 + 1)).collect());
            super::resize_results(t, 200., 671.);
            v.select_hit(50, w, cx);
        });
        cx.run_until_parked();
        for (width, h) in [(960., 99.), (975., 81.), (1000., 81.)] {
            cx.simulate_resize(size(px(width), px(760.)));
            view.read_with(cx, |v, _| {
                let top = v.tab().state.results_top;
                let row = super::hit_rows(v.tab())[50];
                assert_eq!(row.h, h);
                assert!(row.y >= top && row.y + row.h <= top + v.view[1] - super::RESULTS_TOP);
            });
        }
        view.update(cx, |v, cx| {
            v.tab_mut().state.results_top = super::hit_rows(v.tab())[10].y + 23.;
            cx.notify();
        });
        cx.simulate_resize(size(px(960.), px(760.)));
        view.read_with(cx, |v, _| {
            let row = super::hit_rows(v.tab())[10];
            assert_eq!(v.tab().state.results_top, row.y + 23.);
        });
    }

    #[gpui::test]
    fn reopening_find_reveals_matches_selected_while_hidden(cx: &mut gpui::TestAppContext) {
        use crate::viewer::tests::{mount, wait};
        use gpui::{px, size};
        let (_dir, view, cx) = mount(cx);
        cx.simulate_resize(size(px(1000.), px(480.)));
        view.update_in(cx, |v, w, cx| v.command("find", w, cx));
        cx.simulate_keystrokes("t a r g e t");
        wait(&view, cx, "initial results", |v| v.tab().hits.len() == 72);
        let reopen = |cx: &mut gpui::VisualTestContext, selected: usize| {
            view.update_in(cx, |v, w, cx| v.command("find", w, cx));
            cx.run_until_parked();
            view.read_with(cx, |v, _| {
                let tab = v.tab();
                assert_eq!(tab.state.selected, Some(selected));
                let row = super::hit_rows(tab)[selected];
                let top = tab.state.results_top;
                assert!(row.y >= top && row.y + row.h <= top + v.view[1] - super::RESULTS_TOP);
            });
        };
        activate(cx, "escape");
        cx.simulate_resize(size(px(960.), px(760.)));
        activate(cx, "shift-f3");
        reopen(cx, 71);

        view.update_in(cx, |v, w, cx| v.command("toggleSidebar", w, cx));
        cx.simulate_resize(size(px(760.), px(480.)));
        activate(cx, "shift-f3");
        cx.simulate_resize(size(px(960.), px(640.)));
        cx.simulate_resize(size(px(1000.), px(900.)));
        reopen(cx, 70);
    }

    #[gpui::test]
    fn evicted_find_results_follow_sidebar_resize(cx: &mut gpui::TestAppContext) {
        use crate::viewer::tests::{exceed_search_budget, mount, wait};
        use gpui::{px, size};
        let (_dir, view, cx) = mount(cx);
        view.update_in(cx, |v, w, cx| v.command("find", w, cx));
        cx.simulate_keystrokes("t a r g e t");
        wait(&view, cx, "initial results", |v| v.tab().hits.len() == 72);
        view.update_in(cx, |v, w, cx| v.select_hit(50, w, cx));
        let resize_while_inactive = |cx: &mut gpui::VisualTestContext, width| {
            view.update_in(cx, |v, w, cx| {
                exceed_search_budget(v.tab_mut());
                v.command("newTab", w, cx);
                assert!(v.tabs[0].hits.is_empty());
            });
            cx.simulate_resize(size(px(width), px(760.)));
            view.update_in(cx, |v, w, cx| v.activate(0, w, cx));
            wait(&view, cx, "rebuilt results", |v| v.tab().hits.len() == 72);
        };
        resize_while_inactive(cx, 1000.);
        view.update(cx, |v, _| {
            let top = v.tab().state.results_top;
            let rows = super::hit_rows(v.tab());
            assert_eq!(v.tab().state.selected, Some(50));
            let row = rows[50];
            assert!(row.y >= top && row.y + row.h <= top + v.view[1] - super::RESULTS_TOP);
            v.tab_mut().state.results_top = rows[10].y + 23.;
        });
        resize_while_inactive(cx, 960.);
        view.read_with(cx, |v, _| {
            assert_eq!(
                v.tab().state.results_top,
                super::hit_rows(v.tab())[10].y + 23.
            );
        });
    }

    #[gpui::test]
    fn reopening_after_an_inactive_resize_keeps_the_find_position(cx: &mut gpui::TestAppContext) {
        use crate::viewer::tests::{exceed_search_budget, mount, wait};
        use gpui::{px, size};
        for manual in [false, true] {
            let (dir, view, source) = mount(cx);
            view.update_in(source, |v, w, cx| v.command("find", w, cx));
            source.simulate_keystrokes("t a r g e t");
            wait(&view, source, "initial results", |v| {
                v.tab().hits.len() == 72
            });
            view.update_in(source, |v, w, cx| {
                v.select_hit(50, w, cx);
                if manual {
                    v.tab_mut().state.results_top = super::hit_rows(v.tab())[10].y + 23.;
                }
                exceed_search_budget(v.tab_mut());
                v.command("newTab", w, cx);
                assert!(v.tabs[0].hits.is_empty());
            });
            let wide = size(px(1000.), px(760.));
            source.simulate_resize(wide);
            view.update_in(source, |v, w, cx| assert!(v.closing(w, cx, false)));

            let store = crate::storage::Storage::isolated(dir.path().join("profile")).unwrap();
            let saved = store.restore().remove(0);
            let (view, target) =
                cx.add_window_view(|w, cx| super::Viewer::new(store, saved, vec![], None, w, cx));
            target.simulate_resize(wide);
            wait(&view, target, "restored results", |v| {
                v.tab().hits.len() == 72
            });
            view.read_with(target, |v, _| {
                let top = v.tab().state.results_top;
                let rows = super::hit_rows(v.tab());
                assert_eq!(v.tab().state.selected, Some(50));
                if manual {
                    assert_eq!(top, rows[10].y + 23.);
                } else {
                    let row = rows[50];
                    assert!(row.y >= top && row.y + row.h <= top + v.view[1] - super::RESULTS_TOP);
                }
            });
        }
    }

    fn activate(cx: &mut gpui::VisualTestContext, key: &'static str) {
        // GPUI buttons click on release. simulate_keystrokes only sends key down.
        cx.simulate_keystrokes(key);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
    }

    #[gpui::test]
    fn keyboard_reaches_unmounted_chapters(cx: &mut gpui::TestAppContext) {
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        view.update(cx, |v, cx| {
            let tab = v.tab_mut();
            tab.info.as_mut().unwrap().outline = (1..=24)
                .map(|page| Outline {
                    title: format!("Chapter {page}"),
                    page: Some(page),
                    position: None,
                    children: vec![],
                    open: false,
                })
                .collect();
            tab.links.clear();
            cx.notify();
        });
        cx.simulate_keystrokes("o");
        cx.simulate_keystrokes("shift-tab");
        cx.simulate_keystrokes("tab");
        assert!(view.read_with(cx, |v, _| v.tab().outline_top > 0.));
        cx.simulate_keystrokes("home");
        assert_eq!(view.read_with(cx, |v, _| v.tab().outline_top), 0.);
        cx.simulate_keystrokes("pagedown");
        view.read_with(cx, |v, _| {
            assert_eq!(v.tab().state.page, 1);
            assert!(v.tab().outline_top > 0.);
        });
        cx.simulate_keystrokes("end");
        cx.simulate_keystrokes("shift-tab");
        activate(cx, "enter");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 23);
        cx.simulate_keystrokes("down");
        activate(cx, "enter");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 24);
    }

    #[gpui::test]
    fn thumbnail_clicks_keep_one_frame_and_skip_superseded_pages(cx: &mut gpui::TestAppContext) {
        use crate::viewer::tests::{mount, wait};
        use gpui::{Modifiers, point, px};
        let (_dir, view, cx) = mount(cx);
        view.update(cx, |v, cx| {
            let tab = v.tab_mut();
            tab.state.thumbnail_top = super::page_rows(tab)[16].y;
            cx.notify();
        });
        wait(&view, cx, "distant thumbnails", |v| {
            v.tab().image(18, true).is_some()
        });
        view.read_with(cx, |v, _| v.tab().engine.as_ref().unwrap().pause(true));
        for page in [17, 18] {
            let point = view.read_with(cx, |v, _| {
                let tab = v.tab();
                let y = super::page_rows(tab)[page - 1].y - tab.state.thumbnail_top;
                point(px(v.side / 2.), px(v.top + super::PAGES_TOP + y + 40.))
            });
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
            view.read_with(cx, |v, _| {
                let tab = v.tab();
                assert_eq!(tab.state.page, page);
                assert_eq!(tab.displayed[0].page, 1);
                assert!(tab.holding);
                assert!(tab.image(page, false).is_none());
            });
        }
        cx.simulate_keystrokes("b");
        view.read_with(cx, |v, _| {
            assert!(!v.tab().state.sidebar);
            assert!(v.tab().holding);
            assert_eq!(v.tab().displayed[0].page, 1);
            v.tab().engine.as_ref().unwrap().pause(false);
        });
        wait(&view, cx, "last thumbnail clicked", |v| !v.tab().holding);
        view.read_with(cx, |v, _| {
            let tab = v.tab();
            assert_eq!(tab.state.page, 18);
            assert!(tab.image(18, false).is_some());
            assert!(tab.image(1, false).is_none());
            assert!(!tab.text.contains_key(&1));
        });
    }

    #[gpui::test]
    fn closing_sidebar_keeps_the_whole_search_result(cx: &mut gpui::TestAppContext) {
        use crate::viewer::tests::{mount, wait};
        use gpui::{px, size};
        let (_dir, view, cx) = mount(cx);
        cx.simulate_resize(size(px(760.), px(900.)));
        let lines = [[0.10, 0.76, 0.40, 0.78], [0.10, 0.84, 0.30, 0.86]];
        view.update_in(cx, |v, w, cx| {
            let t = v.tab_mut();
            t.engine.as_ref().unwrap().pause(true);
            let mut result = hit(24);
            result.rects = lines.to_vec();
            t.hits = vec![result];
            v.select_hit(0, w, cx);
        });
        cx.run_until_parked();
        let check_lines = |t: &Tab| {
            for line in lines {
                assert!(t.layout.contains_rect(&t.state, 24, line), "{line:?}");
            }
        };
        view.read_with(cx, |v, _| check_lines(v.tab()));
        cx.simulate_keystrokes("b");
        view.read_with(cx, |v, _| {
            assert!(!v.tab().state.sidebar && v.tab().holding);
            check_lines(v.tab());
            v.tab().engine.as_ref().unwrap().pause(false);
        });
        wait(&view, cx, "two-line search result", |v| !v.tab().holding);
        view.read_with(cx, |v, _| check_lines(v.tab()));
    }

    #[gpui::test]
    fn closing_sidebar_keeps_the_rotated_last_page_in_view(cx: &mut gpui::TestAppContext) {
        use crate::viewer::tests::{mount, wait};
        use gpui::{px, size};
        let (_dir, view, cx) = mount(cx);
        cx.simulate_resize(size(px(580.), px(1080.)));
        cx.simulate_keystrokes("shift-r");
        wait(&view, cx, "rotated pages", |v| {
            let t = v.tab();
            t.state.rotation == 90 && t.wanted.iter().all(|k| t.rasters.contains_key(k))
        });
        view.update(cx, |v, cx| {
            v.tab().engine.as_ref().unwrap().pause(true);
            v.jump(24, None, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("b");
        view.read_with(cx, |v, _| {
            let t = v.tab();
            assert!(!t.state.sidebar && t.holding);
            assert_eq!(t.state.page, 24);
            assert!(t.layout.visible(&t.state).contains(&24));
            t.engine.as_ref().unwrap().pause(false);
        });
        wait(&view, cx, "rotated last page", |v| !v.tab().holding);
        view.read_with(cx, |v, _| {
            assert_eq!(v.tab().displayed.last().unwrap().page, 24);
            assert!(v.tab().image(24, false).is_some());
        });
        cx.simulate_keystrokes("b");
        view.read_with(cx, |v, _| {
            let t = v.tab();
            assert!(t.state.sidebar);
            assert_eq!(t.state.page, 24);
            assert!(t.layout.visible(&t.state).contains(&24));
        });
    }

    #[gpui::test]
    fn keyboard_reaches_unmounted_thumbnails_and_results(cx: &mut gpui::TestAppContext) {
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        view.update(cx, |v, cx| {
            v.tab_mut().links.clear();
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-tab");
        cx.simulate_keystrokes("end");
        view.read_with(cx, |v, _| {
            assert_eq!(v.tab().state.page, 1);
            assert!(v.tab().state.thumbnail_top > 0.);
        });
        activate(cx, "enter");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 24);
        cx.simulate_keystrokes("up");
        activate(cx, "enter");
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.page), 23);
        view.update_in(cx, |v, w, cx| {
            w.focus(&v.focus, cx);
            let tab = v.tab_mut();
            tab.links.clear();
            tab.state.panel = "search".into();
            tab.set_hits((1..=24).map(hit).collect());
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-tab");
        cx.simulate_keystrokes("end");
        cx.simulate_keystrokes("up");
        activate(cx, "space");
        view.read_with(cx, |v, _| {
            assert_eq!(v.tab().state.selected, Some(22));
            assert_eq!(v.tab().state.page, 23);
        });
        view.update(cx, |v, cx| {
            let top = v.tab().state.results_top - 800.;
            assert!(top > 0.);
            v.tab_mut().state.results_top = top;
            v.scroll(0., -1600., cx);
            assert!(v.tab().state.page < 23);
            assert_eq!(v.tab().state.results_top, top);
        });
    }

    #[gpui::test]
    fn growing_the_outline_view_restores_entries_above_the_old_offset(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{px, size};
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        cx.simulate_resize(size(px(760.), px(480.)));
        view.update_in(cx, |v, w, cx| {
            let t = v.tab_mut();
            t.info.as_mut().unwrap().outline = (1..=15)
                .map(|page| Outline {
                    title: format!("Chapter {page}"),
                    page: Some(page),
                    position: None,
                    children: vec![],
                    open: false,
                })
                .collect();
            t.outline_top = 201.;
            v.command("contents", w, cx);
        });
        cx.run_until_parked();
        assert!(view.read_with(cx, |v, _| v.tab().outline_top > 0.));
        cx.simulate_resize(size(px(760.), px(860.)));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.tab().outline_top), 0.);
    }

    #[gpui::test]
    fn zoom_and_initial_layout_reveal_the_active_thumbnail(cx: &mut gpui::TestAppContext) {
        use gpui::{px, size};
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        cx.simulate_resize(size(px(760.), px(480.)));
        view.update_in(cx, |v, w, cx| {
            v.go(5, None, w, cx);
            v.scroll(0., 551., cx);
            let t = v.tab();
            assert_eq!(t.state.page, 5);
            let anchor = t.layout.anchor(&t.state, [250., v.view[1] - 1.]);
            v.zoom(3., anchor, cx);
        });
        cx.run_until_parked();
        let visible = |v: &super::Viewer, page| {
            let t = v.tab();
            assert_eq!(t.state.page, page);
            let (_, [_, h], y) = super::page_cards(t, v.view[1], 0.)
                .find(|row| row.0 == page)
                .unwrap();
            assert!(y >= 0. && y + h + super::CARD_EXTRA <= v.view[1] - super::PAGES_TOP);
        };
        view.update(cx, |v, cx| {
            visible(v, 6);
            let t = v.tab_mut();
            t.layout = Default::default();
            t.state.top = 0.;
            t.state.page = 24;
            t.state.thumbnail_top = 0.;
            cx.notify();
        });
        cx.run_until_parked();
        view.update(cx, |v, cx| {
            visible(v, 24);
            v.tab_mut().state.thumbnail_top = 300.;
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.tab().state.thumbnail_top), 300.);
    }

    #[gpui::test]
    fn rotating_a_middle_page_keeps_its_thumbnail_in_view(cx: &mut gpui::TestAppContext) {
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        view.update_in(cx, |v, w, cx| v.go(12, None, w, cx));
        cx.run_until_parked();
        for rotation in [90, 180] {
            cx.simulate_keystrokes(if rotation == 90 {
                "shift-r"
            } else {
                "b shift-r b"
            });
            view.read_with(cx, |v, _| {
                let t = v.tab();
                assert_eq!((t.state.page, t.state.rotation), (12, rotation));
                assert!(
                    t.wanted
                        .iter()
                        .any(|k| k.thumbnail && k.page == 12 && k.rotation == rotation)
                );
                let (_, [_, h], y) = super::page_cards(t, v.view[1], 0.)
                    .find(|row| row.0 == 12)
                    .unwrap();
                assert!(y >= 0. && y + h + super::CARD_EXTRA <= v.view[1] - super::PAGES_TOP);
            });
        }
    }

    #[gpui::test]
    fn scrollbar_tracks_drag_outside_track(cx: &mut gpui::TestAppContext) {
        use gpui::{Modifiers, MouseButton, point, px};
        let (_dir, view, cx) = crate::viewer::tests::mount(cx);
        let start = view.read_with(cx, |v, _| {
            point(px(v.side - 5.), px(v.top + super::PAGES_TOP + 10.))
        });
        let end = point(px(420.), px(756.));
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        view.read_with(cx, |v, _| {
            assert_eq!(v.tab().state.page, 1);
            assert_eq!(super::thumbnails(v.tab(), v.view[1]).last().unwrap().0, 24);
        });
    }

    #[test]
    fn collapsing_a_chapter_preserves_child_state() {
        let mut tab = tab();
        let node = |children| Outline {
            title: "Chapter".into(),
            page: Some(2),
            position: None,
            children,
            open: true,
        };
        tab.info.as_mut().unwrap().outline = vec![node(vec![node(vec![node(vec![])])])];
        let count = |tab: &Tab| {
            let mut rows = 0;
            visit_outline(
                &tab.info.as_ref().unwrap().outline,
                &mut vec![],
                &mut |_, _| rows += 1,
            );
            rows
        };
        assert_eq!(count(&tab), 3);
        toggle_outline(&mut tab, &[0, 0]);
        assert_eq!(count(&tab), 2);
        toggle_outline(&mut tab, &[0]);
        assert_eq!(count(&tab), 1);
        toggle_outline(&mut tab, &[0]);
        assert_eq!(count(&tab), 2);
    }
}

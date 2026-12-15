use crate::{
    chrome::Theme,
    i18n::{plural, tr},
    layout::thumbnail,
    pdf::{Hit, Outline},
    viewer::{Tab, Viewer},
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

// Use the same positions for requesting, painting and revealing mixed-size
// pages. Keep the requested set confined to the viewport plus a small margin.
fn page_rows(tab: &Tab) -> impl Iterator<Item = (usize, [f32; 2], f32)> + '_ {
    let sizes = tab
        .info
        .as_ref()
        .map(|info| info.pages.as_slice())
        .unwrap_or_default();
    sizes.iter().enumerate().scan(4., move |y, (i, &size)| {
        let size = thumbnail(size, tab.state.rotation);
        let row = (i + 1, size, *y);
        *y += size[1] + CARD_EXTRA + CARD_GAP;
        Some(row)
    })
}

fn thumbnail_offset(tab: &Tab, height: f32) -> f32 {
    // Rotation or restoring a shorter document can put a saved offset past
    // the end. Painting and the raster request must agree on the correction.
    let top = tab.state.thumbnail_top.max(0.);
    if top == 0. {
        return 0.;
    }
    let bottom = page_rows(tab)
        .last()
        .map_or(0., |(_, size, y)| y + size[1] + CARD_EXTRA);
    top.min((bottom + 16. - (height - PAGES_TOP)).max(0.))
}

pub fn thumbnails(tab: &Tab, height: f32) -> Vec<(usize, f32)> {
    if !tab.state.sidebar || panel(tab) != "pages" {
        return vec![];
    }
    let top = thumbnail_offset(tab, height);
    page_rows(tab)
        .take_while(|(_, _, y)| *y <= top + height - PAGES_TOP + 180.)
        .filter(|(_, size, y)| y + size[1] + CARD_EXTRA >= top - 180.)
        .map(|(page, size, _)| (page, size[0]))
        .collect()
}

fn hit_rows(tab: &Tab) -> impl Iterator<Item = (usize, &Hit, f32, f32)> {
    tab.hits.iter().enumerate().scan(4., |y, (index, hit)| {
        let height = if hit.snippet.len() > 64 { 99. } else { 81. };
        let row = (index, hit, *y, height);
        *y += height;
        Some(row)
    })
}

fn reveal_row(top: &mut f32, y: f32, h: f32, view: f32) {
    if y < *top + 8. {
        *top = (y - 8.).max(0.);
    } else if y + h > *top + view - 8. {
        *top = (y + h - view + 8.).min(y).max(0.);
    }
}

pub fn reveal(tab: &mut Tab, height: f32) {
    match panel(tab) {
        "pages" => {
            let item = page_rows(tab).nth(tab.state.page.saturating_sub(1));
            if let Some((_, [_, h], y)) = item {
                reveal_row(
                    &mut tab.state.thumbnail_top,
                    y,
                    h + CARD_EXTRA,
                    height - PAGES_TOP,
                );
            }
        }
        "find" => {
            let item = tab
                .state
                .selected
                .and_then(|selected| hit_rows(tab).nth(selected));
            if let Some((_, _, y, h)) = item {
                reveal_row(&mut tab.state.results_top, y, h, height - RESULTS_TOP);
            }
        }
        _ => {}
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

fn scroll_area(tab: &Tab, height: f32, bottom: f32, cx: &mut Context<Viewer>) -> Stateful<Div> {
    let name = panel(tab);
    let offset = match name {
        "pages" => PAGES_TOP,
        "find" => RESULTS_TOP,
        _ => OUTLINE_TOP,
    };
    let max = (bottom + 16. - (height - offset)).max(0.);
    div()
        .id(("sidebar-body", offset as usize))
        .role(Role::TabPanel)
        .aria_label(tr(name))
        .absolute()
        .top(px(offset))
        .bottom_0()
        .left_0()
        .right_0()
        .overflow_hidden()
        .on_scroll(cx.listener(move |view, event: &ScrollEvent, _, cx| {
            cx.stop_propagation();
            let delta = f32::from(event.delta.pixel_delta(px(36.)).y);
            let tab = view.tab_mut();
            let top = match name {
                "pages" => &mut tab.state.thumbnail_top,
                "find" => &mut tab.state.results_top,
                _ => &mut tab.outline_top,
            };
            *top = (top.min(max) - delta).clamp(0., max);
            view.changed(cx);
        }))
}

fn page_panel(
    tab: &Tab,
    width: f32,
    height: f32,
    dark_paper: bool,
    theme: &Theme,
    cx: &mut Context<Viewer>,
) -> Div {
    let top = thumbnail_offset(tab, height);
    let mut bottom = 0.;
    let mut cards = Vec::new();
    let hover = rgb(theme.hover);
    for (page, [w, h], y) in page_rows(tab) {
        bottom = y + h + CARD_EXTRA;
        if bottom < top || y > top + height - PAGES_TOP {
            continue;
        }
        let current = page == tab.state.page;
        let mut paper = div()
            .w(px(w + 2.))
            .h(px(h + 2.))
            .flex_none()
            .bg(rgb(if dark_paper { 0x232428 } else { 0xffffff }))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(theme.border));
        if let Some(image) = tab.image(page, true) {
            paper = paper.child(img(image).size_full());
        } else {
            paper = paper.flex().items_center().justify_center().child(
                div().flex().flex_col().gap(px(12.)).children(
                    (0..4).map(|_| div().w(px(w * 0.65)).h(px(2.)).bg(rgb(theme.border))),
                ),
            );
        }
        cards.push(
            action(
                ("thumbnail", page),
                tr("page").replace("{page}", &page.to_string()),
                theme,
            )
            .aria_selected(current)
            .absolute()
            .left(px((width - 1. - 164.) / 2.))
            .top(px(y - top))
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
            .on_click(cx.listener(move |view, _, w, cx| view.go(page, None, w, cx))),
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
        .child(scroll_area(tab, height, bottom, cx).children(cards))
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

fn results(tab: &Tab, height: f32, theme: &Theme, cx: &mut Context<Viewer>) -> Stateful<Div> {
    let top = tab.state.results_top;
    let mut rows = Vec::new();
    let mut bottom = 0.;
    let hover = rgb(theme.hover);
    for (index, hit, y, h) in hit_rows(tab) {
        bottom = y + h;
        if bottom < top || y > top + height - RESULTS_TOP {
            continue;
        }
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
            action(("result", index), label.clone(), theme)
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
    scroll_area(tab, height, bottom, cx).children(rows)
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

fn contents(
    tab: &Tab,
    width: f32,
    height: f32,
    theme: &Theme,
    cx: &mut Context<Viewer>,
) -> Stateful<Div> {
    let Some(info) = &tab.info else {
        return scroll_area(tab, height, 0., cx)
            .p(px(8.))
            .child(tr("openToSeeContents"));
    };
    if info.outline.is_empty() {
        return scroll_area(tab, height, 0., cx)
            .p(px(8.))
            .child(tr("noContents"));
    }
    let top = tab.outline_top;
    let hover = rgb(theme.hover);
    let mut y = 8.;
    let mut rows = Vec::new();
    let mut row_id = 0usize;
    visit_outline(&info.outline, &mut vec![], &mut |item, path| {
        row_id += 1;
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
        let row_top = y;
        y += h;
        if y < top || row_top > top + height - OUTLINE_TOP {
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
                action(("expand", row_id), label, theme)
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
        let label = action(("outline", row_id), name.to_owned(), theme)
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
                        if !event.is_keyboard() {
                            w.focus(&view.focus, cx);
                        }
                        view.go(page, position, w, cx);
                    },
                ))
            })
            .when(item.page.is_none(), |el| el.tab_stop(false).opacity(0.4));
        rows.push(row.child(label));
    });
    scroll_area(tab, height, y, cx).children(rows)
}

impl Viewer {
    fn search_panel(&self, height: f32, theme: &Theme, w: &Window, cx: &mut Context<Self>) -> Div {
        let tab = self.tab();
        let hover = rgb(theme.hover);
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
                    action(name, tr(name), theme)
                        .size(px(32.))
                        .rounded_full()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.))
                        .child(arrow)
                        .when(tab.hits.is_empty(), |el| el.tab_stop(false).opacity(0.4))
                        .when(!tab.hits.is_empty(), |el| {
                            el.hover(move |s| s.bg(hover)).on_click(
                                cx.listener(move |view, _, w, cx| view.command(name, w, cx)),
                            )
                        })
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
            .child(results(tab, height, theme, cx))
    }

    pub fn sidebar(
        &self,
        width: f32,
        height: f32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = self.tab();
        let active = panel(tab);
        let theme = Theme::new(self.dark);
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
            .children(TABS.into_iter().enumerate().map(|(i, name)| {
                let current = name == active;
                // The selected tab keeps the same focus handle across arrow-key changes.
                let id = if current { "sidebar-active" } else { name };
                action(id, tr(name), &theme)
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
                    .when(current, |el| {
                        el.bg(rgb(theme.panel))
                            .border_color(rgb(theme.border))
                            .text_color(text)
                            .shadow_sm()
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
        let panel = match active {
            "find" => self.search_panel(height, &theme, w, cx).into_any_element(),
            "contents" => contents(tab, width, height, &theme, cx).into_any_element(),
            _ => page_panel(tab, width, height, self.dark_paper, &theme, cx).into_any_element(),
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
        Tab {
            info: Some(Info {
                pages: [[612., 792.], [500., 792.]].repeat(120),
                fingerprint: String::new(),
                outline: vec![],
            }),
            ..Default::default()
        }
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
    fn wrapped_results_scroll_independently_of_pages() {
        let mut tab = tab();
        tab.state.panel = "search".into();
        tab.state.thumbnail_top = 250.;
        tab.hits = vec![
            Hit {
                page: 1,
                occurrence: 1,
                range: 0..1,
                snippet: "a".into(),
                matched: 0..1,
                rects: vec![],
            };
            100
        ];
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

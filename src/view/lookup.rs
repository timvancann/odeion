//! MusicBrainz sheet. Each scroll child corresponds to one keyboard row.
use super::*;
use crate::musicbrainz::{Click, Line, Lookup};

fn cell(value: impl Into<String>) -> Div {
    div().flex_1().min_w_0().child(value.into())
}
fn bar() -> Div {
    div().flex().flex_none().items_center().gap_3()
}
fn check(checked: bool) -> Div {
    let t = t();
    div()
        .size(px(16.))
        .flex_none()
        .rounded_sm()
        .border_1()
        .border_color(rgb(if checked { t.accent_fill } else { t.text_dim }))
        .when(checked, |d| d.bg(rgb(t.accent_fill)).child(icon("check", 14., t.on_accent)))
}
impl Odeion {
    fn lookup_click(&mut self, click: Click) {
        if let Some(l) = &mut self.lookup {
            l.click(click);
            self.lookup_scroll.scroll_to_item(l.at);
            if l.close {
                self.lookup = None
            }
        }
    }

    fn lookup_row(&self, i: usize, line: Line, active: bool, cx: &mut Context<Self>) -> Div {
        let t = t();
        let checkbox = |on: bool, cx: &mut Context<Self>| {
            div().id(("mb-check", i)).flex_none().p_1().cursor_pointer().child(check(on)).on_click(cx.listener(
                move |o, _, _, cx| {
                    cx.stop_propagation();
                    o.lookup_click(Click::Check(i));
                    cx.notify()
                },
            ))
        };
        let row = bar()
            .id(("mb-row", i))
            .min_h(px(36.))
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(rgb(t.border))
            .when(active, |d| d.bg(rgb(t.selection)))
            .when(!active, |d| d.hover(|d| d.bg(rgb(t.hover))))
            .cursor_pointer()
            .on_click(cx.listener(move |o, _, _, cx| {
                o.lookup_click(Click::Open(i));
                cx.notify()
            }));
        let mut container = div().flex_none().flex().flex_col();
        let content = match line {
            Line::Song { name, duration, changes, matched, included, open } => row
                .when(open && !active, |d| d.bg(rgb(t.accent_soft)))
                .child(checkbox(included, cx))
                .child(cell(name).truncate())
                .child(div().w(px(52.)).font_family(MONO).text_xs().text_color(rgb(t.text_dim)).child(duration))
                .child(div().w(px(98.)).text_color(rgb(t.text_dim)).child(changes))
                .child(
                    div()
                        .w(px(82.))
                        .text_color(rgb(if matched { t.accent_text } else { t.marker }))
                        .child(if matched { "Matched" } else { "Review" }),
                )
                .child(icon(if open { "chevron-up" } else { "chevron-down" }, 15., t.text_dim)),
            Line::Field { name, current, value, checked, editing, warning, first } => {
                if first {
                    container = container.child(
                        bar()
                            .h(px(30.))
                            .px_3()
                            .bg(rgb(t.raised))
                            .text_xs()
                            .text_color(rgb(t.text_dim))
                            .child(div().w(px(24.)))
                            .child(div().w(px(64.)).child("Field"))
                            .child(cell("In file"))
                            .child(div().w(px(16.)))
                            .child(cell("MusicBrainz")),
                    )
                }
                row.child(checkbox(checked, cx))
                    .child(div().w(px(64.)).child(name))
                    .child(cell(current.clone()).text_color(rgb(t.text_dim)).when(!warning.is_empty(), |d| {
                        d.child(div().text_xs().text_color(rgb(t.danger)).child(warning))
                    }))
                    .child(div().w(px(16.)).text_color(rgb(t.text_dim)).child(if current == value {
                        "="
                    } else {
                        "→"
                    }))
                    .child(
                        cell(value)
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .cursor_text()
                            .border_color(rgb(if editing { t.focus } else { t.border }))
                            .bg(rgb(t.surface))
                            .text_color(rgb(if checked || editing { t.accent_text } else { t.text })),
                    )
            }
            Line::Input(label, value) => row.child(div().w(px(82.)).text_color(rgb(t.text_dim)).child(label)).child(
                cell(value)
                    .min_h(px(29.))
                    .cursor_text()
                    .px_2()
                    .py_1()
                    .border_1()
                    .rounded_md()
                    .bg(rgb(t.surface))
                    .border_color(rgb(if active { t.focus } else { t.border })),
            ),
            Line::Option(label, on) => row.child(check(on)).child(cell(label)),
            Line::Result(label, detail) => {
                row.py_2()
                    .child(cell(label).when(!detail.is_empty(), |d| {
                        d.child(div().text_xs().text_color(rgb(t.text_dim)).child(detail))
                    }))
                    .child(icon("chevron-right", 16., t.text_dim))
            }
            Line::Text(label, action) => row
                .when(!action, |d| d.text_xs().text_color(rgb(t.text_dim)).cursor_default())
                .child(cell(label))
                .when(action, |d| d.child(icon("chevron-right", 15., t.accent_text))),
        };
        container.child(content)
    }
    pub(super) fn render_lookup(&self, l: &Lookup, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = t();
        let review = l.reviewing();
        let compare = l.comparing();
        let album = review && l.album();
        let editions = l.editions();
        let lines = l
            .lines()
            .into_iter()
            .enumerate()
            .map(|(i, line)| self.lookup_row(i, line, l.at == i, cx))
            .collect::<Vec<_>>();
        let mut head = bar().px_4().py_3().child(cell(l.title()).text_lg());
        if review {
            head = head.child(
                self.choice("mb-search", "Change search", "", t.accent_text, cx, |o| o.lookup_click(Click::Search)),
            );
        }
        head =
            head.child(self.button("mb-close", "x", "Return to Edit info", &[], false, cx, |o, _, _| o.lookup = None));
        let mut meta = bar().px_4().py_3().bg(rgb(t.raised));
        if review {
            let cover = l.path().and_then(|path| self.track_at(path)).and_then(|track| track.cover);
            let art = if let Some(im) = l.image() {
                img(im).size(px(64.)).object_fit(ObjectFit::Contain).into_any_element()
            } else if let Some(path) = cover {
                img(path).size(px(52.)).rounded_md().into_any_element()
            } else {
                icon("disc", 34., t.text_dim).into_any_element()
            };
            meta = meta.child(art)
        }
        meta = meta.child(
            div()
                .flex_1()
                .min_w_0()
                .when(review, |d| d.child(l.source().to_owned()))
                .child(div().text_color(rgb(t.text_dim)).text_sm().child(l.subtitle())),
        );
        if editions.len() > 1 {
            meta = meta.child(self.choice(
                "mb-compare",
                if compare { "Hide editions" } else { "Compare editions" },
                "← →",
                t.accent_text,
                cx,
                |o| o.lookup_click(Click::Compare),
            ));
        }
        let mut body = div().flex().min_h_0().flex_1();
        if compare {
            let choices = editions
                .into_iter()
                .enumerate()
                .map(|(i, (label, info, on))| {
                    div()
                        .id(("mb-edition", i))
                        .p_3()
                        .cursor_pointer()
                        .rounded_md()
                        .when(on, |d| d.bg(rgb(t.accent_soft)).text_color(rgb(t.accent_text)))
                        .when(!on, |d| d.hover(|d| d.bg(rgb(t.hover))))
                        .child(label)
                        .child(div().mt_1().text_xs().text_color(rgb(t.text_dim)).child(info))
                        .on_click(cx.listener(move |o, _, _, cx| {
                            o.lookup_click(Click::Edition(i));
                            cx.notify()
                        }))
                })
                .collect::<Vec<_>>();
            body = body.child(
                div()
                    .id("mb-editions")
                    .w(px(212.))
                    .flex_none()
                    .bg(rgb(t.raised))
                    .overflow_y_scroll()
                    .p_2()
                    .children(choices),
            )
        }
        body = body.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .when(album, |d| {
                    d.child(
                        bar()
                            .px_3()
                            .h(px(32.))
                            .text_color(rgb(t.text_dim))
                            .text_xs()
                            .border_b_1()
                            .border_color(rgb(t.border))
                            .child(div().w(px(24.)))
                            .child(cell("Local file"))
                            .child(div().w(px(52.)).child("Time"))
                            .child(div().w(px(98.)).child("Changes"))
                            .child(div().w(px(82.)).child("Match"))
                            .child(div().w(px(15.))),
                    )
                })
                .child(
                    div()
                        .id("mb-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.lookup_scroll)
                        .children(lines),
                ),
        );
        let mut foot = bar()
            .px_4()
            .py_3()
            .bg(rgb(t.raised))
            .child(self.choice("mb-back", "Back", "Esc", t.text, cx, |o| o.lookup_click(Click::Back)))
            .child(cell(l.status()).text_xs().text_color(rgb(t.text_dim)));
        if review {
            foot = foot.child(div().text_xs().text_color(rgb(t.text_dim)).child(l.hint()))
        }
        if review || l.final_page() {
            let save = l.final_page();
            foot = foot.child(
                self.choice(
                    "mb-primary",
                    if save { "Save" } else { "Review changes" },
                    "",
                    t.on_accent,
                    cx,
                    move |o| {
                        if save { o.save_lookup() } else { o.lookup_click(Click::Review) }
                    },
                )
                .bg(rgb(t.accent_fill))
                .hover(|d| d.opacity(0.9))
                .px_4()
                .h(px(34.)),
            )
        }
        overlay("musicbrainz").child(
            div()
                .id("mb-panel")
                .w(px(if compare {
                    980.
                } else if album {
                    850.
                } else {
                    710.
                }))
                .max_w_full()
                .h(px(if album { 690. } else { 605. }))
                .max_h_full()
                .flex()
                .flex_col()
                .rounded_lg()
                .overflow_hidden()
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.surface))
                .text_sm()
                .text_color(rgb(t.text))
                .child(head)
                .child(meta)
                .when(!l.message.is_empty(), |d| {
                    d.child(div().px_4().py_2().flex_none().text_color(rgb(t.accent_text)).child(l.message.clone()))
                })
                .child(body)
                .child(foot),
        )
    }
}

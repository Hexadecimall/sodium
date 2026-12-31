//! GPUI renderer for the compact Command Palette (`Ctrl+Shift+P`) with mouse
//! wheel scrolling, mouse hover selection, click execution, and sub-sections.

use gpui::{
    div, prelude::*, px, AnyElement, Context, MouseButton, ScrollDelta, SharedString, Window,
};

use crate::grid::Rgb;
use crate::palette::{PalettePage, VISIBLE_ROWS};
use crate::SodiumApp;

pub fn render_command_palette(
    app: &SodiumApp,
    _window: &mut Window,
    cx: &mut Context<SodiumApp>,
) -> AnyElement {
    let p = app.palette.anim_progress.clamp(0.0, 1.0);
    let page_p = app.palette.page_anim.clamp(0.0, 1.0);
    let card_top = 8.0 + 20.0 * p;
    let body_offset_x = (1.0 - page_p) * 12.0;

    let t = &app.theme;
    let panel_bg = t.background.blend(Rgb(8, 10, 16), 0.18).to_hsla(0.98 * p);
    let fg = t.foreground.to_hsla(p);
    let fg_dim = t.foreground.to_hsla(0.55 * p);
    let accent = t.accent.to_hsla(p);
    let border = t.accent.to_hsla(0.55 * p);

    let prompt_label = app.palette.page.prompt();
    let caret_vis = app.menu_caret_visible();

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .p(px(5.0))
        .pl(px(5.0 + body_offset_x));

    let total_rows: usize;

    if app.palette.page == PalettePage::EnvVars {
        let vars = app.palette.filtered_env_vars();
        total_rows = vars.len();
        let selected = app.palette.selected.min(total_rows.saturating_sub(1));
        let max_scroll = total_rows.saturating_sub(VISIBLE_ROWS);
        let start = app.palette.scroll_offset.min(max_scroll);
        let end = (start + VISIBLE_ROWS).min(total_rows);

        for (offset, (k, v)) in vars[start..end].iter().enumerate() {
            let idx = start + offset;
            let is_sel = idx == selected;
            let copy_val = format!("{k}={v}");
            let short_v = if v.chars().count() > 56 {
                let s: String = v.chars().take(55).collect();
                format!("{s}…")
            } else {
                v.clone()
            };
            body = body.child(
                div()
                    .id(SharedString::from(format!("env-row-{idx}")))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .bg(if is_sel {
                        t.accent.to_hsla(0.24 * p * page_p)
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .when(app.palette.open, |d| {
                        d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && this.palette.selected != idx {
                                this.palette.selected = idx;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy_val.clone(),
                                ));
                                this.show_toast("Copied env var to clipboard");
                                this.palette.close();
                                cx.notify();
                            }),
                        )
                    })
                    .child(div().text_color(accent).child(k.clone()))
                    .child(div().text_color(fg_dim).child(short_v)),
            );
        }
    } else {
        let items = app.palette.filtered_items(t);
        total_rows = items.len();
        let selected = app.palette.selected.min(total_rows.saturating_sub(1));
        let max_scroll = total_rows.saturating_sub(VISIBLE_ROWS);
        let start = app.palette.scroll_offset.min(max_scroll);
        let end = (start + VISIBLE_ROWS).min(total_rows);

        for (offset, item) in items[start..end].iter().enumerate() {
            let idx = start + offset;
            let is_sel = idx == selected;
            let action = item.action.clone();

            body = body.child(
                div()
                    .id(SharedString::from(format!("pal-item-{idx}")))
                    .px(px(10.0))
                    .pl(px(if is_sel { 13.0 } else { 10.0 }))
                    .py(px(5.5))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .bg(if is_sel {
                        t.accent.to_hsla(0.28 * p * page_p)
                    } else {
                        gpui::transparent_black()
                    })
                    .border_l_2()
                    .border_color(if is_sel {
                        t.accent.to_hsla(0.95 * p * page_p)
                    } else {
                        gpui::transparent_black()
                    })
                    .active(|s| s.bg(t.accent.to_hsla(0.42 * p * page_p)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.5))
                    .text_color(if is_sel {
                        t.foreground.to_hsla(p * page_p)
                    } else {
                        t.foreground.to_hsla(0.86 * p * page_p)
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.palette.selected != idx {
                            this.palette.selected = idx;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.palette.selected = idx;
                            this.execute_palette_action(action.clone(), window, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .when(item.active, |d| {
                                d.child(div().text_color(accent).child("●"))
                            })
                            .child(item.label.clone()),
                    )
                    .when(item.submenu, |d| {
                        d.child(div().text_color(fg_dim).child("›"))
                    }),
            );
        }

        if items.is_empty() {
            body = body.child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .text_color(fg_dim)
                    .child("No matches"),
            );
        }
    }

    let back_btn = (app.palette.page != PalettePage::Root).then(|| {
        div()
            .id("pal-back-btn")
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .bg(t.foreground.to_hsla(0.08))
            .text_size(px(11.0))
            .text_color(fg_dim)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.palette.back_or_close();
                    cx.notify();
                }),
            )
            .child("←")
    });

    div()
        .id("palette-backdrop")
        .absolute()
        .inset_0()
        .bg(gpui::Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.0,
            a: 0.28 * p,
        })
        .pt(px(card_top))
        .flex()
        .justify_center()
        .items_start()
        .when(app.palette.open, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.palette.close();
                    cx.notify();
                }),
            )
        })
        .child(
            div()
                .id("palette-card")
                .w(px(480.0 + 20.0 * p))
                .max_w_full()
                .rounded(px(9.0))
                .bg(panel_bg)
                .border_1()
                .border_color(border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_scroll(cx.listener(move |this, ev: &gpui::ScrollEvent, _, cx| {
                    cx.stop_propagation();
                    let dy = match ev.delta {
                        ScrollDelta::Lines(pt) => pt.y,
                        ScrollDelta::Pixels(pt) => f32::from(pt.y) / 22.0,
                    };
                    if dy.abs() < 0.01 {
                        return;
                    }
                    let step = (dy.abs().ceil() as isize).max(1);
                    let delta = if dy > 0.0 { -step } else { step };
                    this.palette.scroll_by(delta, total_rows);
                    cx.notify();
                }))
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_b_1()
                        .border_color(t.foreground.to_hsla(0.10 * p))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .children(back_btn)
                        .child(div().text_size(px(13.0)).text_color(accent).child(prompt_label))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.0))
                                .text_color(fg)
                                .child(crate::ui_settings::render_text_input(
                                    &app.palette.input,
                                    "Type a command...",
                                    fg,
                                    fg_dim,
                                    accent,
                                    t.accent.to_hsla(0.32 * p),
                                    caret_vis,
                                )),
                        ),
                )
                .child(body),
        )
        .into_any_element()
}

//! GPUI Settings overlay (`Ctrl+Shift+P` -> Open Settings, or `Ctrl+,`).
//! Clean, compact, zero fluff — every control applies live and auto-saves.

use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, SharedString, Window};

use crate::config::{
    hex, parse_hex, BorderStyle, ChromeMode, CursorShape, CursorTrailStyle, DropdownPosition,
    ShellProfile, TabBarMode, Theme, WindowBackdrop, WindowShape, PALETTE_KEYS, THEME_PRESETS,
};
use crate::grid::Rgb;
use crate::settings::{
    ColorSlot, SettingsTab, SettingsTextField, TextInput, FONT_PRESETS, QUICK_COLOR_SWATCHES,
};
use crate::SodiumApp;

/// Clean GPUI text-input renderer with a real 1.5px vertical accent caret
/// positioned at the exact character index and an accent highlight for Ctrl+A
/// select-all (no janky Unicode block cursor!).
pub fn render_text_input(
    input: &TextInput,
    placeholder: &str,
    fg: gpui::Hsla,
    placeholder_fg: gpui::Hsla,
    caret_color: gpui::Hsla,
    sel_bg: gpui::Hsla,
    caret_visible: bool,
) -> gpui::Div {
    let caret = div()
        .w(px(1.5))
        .h(px(14.0))
        .rounded(px(1.0))
        .bg(if caret_visible {
            caret_color
        } else {
            gpui::Hsla {
                a: caret_color.a * 0.14,
                ..caret_color
            }
        });

    if input.is_empty() {
        return div()
            .flex()
            .items_center()
            .child(caret)
            .when(!placeholder.is_empty(), |d| {
                d.child(
                    div()
                        .ml(px(2.0))
                        .text_color(placeholder_fg)
                        .child(placeholder.to_string()),
                )
            });
    }

    if input.select_all {
        return div()
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_nowrap()
            .items_center()
            .child(
                div()
                    .px(px(2.0))
                    .rounded(px(3.0))
                    .bg(sel_bg)
                    .text_color(fg)
                    .whitespace_nowrap()
                    .child(input.text.clone()),
            )
            .child(caret);
    }

    let (before, after) = input.split_at_cursor();
    let mut row = div()
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_nowrap()
        .items_center();
    if !before.is_empty() {
        row = row.child(
            div()
                .text_color(fg)
                .whitespace_nowrap()
                .child(before.to_string()),
        );
    }
    row = row.child(caret);
    if !after.is_empty() {
        row = row.child(
            div()
                .text_color(fg)
                .whitespace_nowrap()
                .child(after.to_string()),
        );
    }
    row
}

fn get_color_slot(theme: &Theme, slot: ColorSlot) -> Rgb {
    match slot {
        ColorSlot::Background => theme.background,
        ColorSlot::Foreground => theme.foreground,
        ColorSlot::Cursor => theme.cursor,
        ColorSlot::Accent => theme.accent,
        ColorSlot::SelectionBg => theme.selection_bg,
        ColorSlot::Ansi(i) => theme.palette[i.min(15)],
    }
}

pub fn set_color_slot(theme: &mut Theme, slot: ColorSlot, rgb: Rgb) {
    match slot {
        ColorSlot::Background => theme.background = rgb,
        ColorSlot::Foreground => theme.foreground = rgb,
        ColorSlot::Cursor => theme.cursor = rgb,
        ColorSlot::Accent => theme.accent = rgb,
        ColorSlot::SelectionBg => theme.selection_bg = rgb,
        ColorSlot::Ansi(i) => {
            if i < 16 {
                theme.palette[i] = rgb;
            }
        }
    }
}

pub fn render_settings_studio(
    app: &SodiumApp,
    _window: &mut Window,
    cx: &mut Context<SodiumApp>,
) -> AnyElement {
    let p = app.settings.anim_progress.clamp(0.0, 1.0);
    let tab_p = app.settings.tab_anim.clamp(0.0, 1.0);
    let slide_y = (1.0 - p) * 18.0;
    let tab_slide_x = (1.0 - tab_p) * 10.0;

    let t = &app.theme;
    let panel_bg = t.background.blend(Rgb(10, 12, 18), 0.22).to_hsla(0.98 * p);
    let sidebar_bg = t.background.blend(Rgb(0, 0, 0), 0.25).to_hsla(0.98 * p);
    let card_bg = t.background.blend(t.foreground, 0.05).to_hsla(0.95 * p);
    let card_border = t.foreground.to_hsla(0.12 * p);
    let fg = t.foreground.to_hsla(p);
    let fg_dim = t.foreground.to_hsla(0.62 * p);
    let accent = t.accent.to_hsla(p);
    let active_tab = app.settings.tab;

    let mut sidebar = div()
        .w(px(165.0))
        .h_full()
        .bg(sidebar_bg)
        .border_r_1()
        .border_color(card_border)
        .p(px(12.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .pb(px(8.0))
                .mb(px(4.0))
                .border_b_1()
                .border_color(card_border)
                .text_size(px(14.0))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(fg)
                .child("Settings"),
        );

    for &tab in SettingsTab::ALL {
        let selected = tab == active_tab;
        sidebar = sidebar.child(
            div()
                .id(SharedString::from(format!("settings-tab-{}", tab.label())))
                .px(px(9.0))
                .pl(px(if selected { 11.0 } else { 9.0 }))
                .py(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if selected {
                    t.accent.to_hsla(0.22)
                } else {
                    gpui::transparent_black()
                })
                .border_l_2()
                .border_color(if selected {
                    t.accent.to_hsla(0.92)
                } else {
                    gpui::transparent_black()
                })
                .hover(move |s| {
                    if selected {
                        s.bg(t.accent.to_hsla(0.30))
                    } else {
                        s.bg(t.foreground.to_hsla(0.08)).pl(px(11.0))
                    }
                })
                .active(move |s| s.bg(t.accent.to_hsla(0.36)))
                .text_color(if selected { fg } else { fg_dim })
                .text_size(px(12.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        commit_settings_text_input(this, window, cx);
                        this.settings.select_tab(tab);
                        this.anim_wake_flag
                            .store(true, std::sync::atomic::Ordering::Release);
                        cx.notify();
                    }),
                )
                .child(tab.label()),
        );
    }

    sidebar = sidebar.child(div().flex_1()).child(
        div()
            .pt(px(8.0))
            .border_t_1()
            .border_color(card_border)
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .id("settings-reset-btn")
                    .px(px(9.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(card_bg)
                    .border_1()
                    .border_color(card_border)
                    .hover(|s| {
                        s.bg(t.foreground.to_hsla(0.12))
                            .border_color(t.foreground.to_hsla(0.28))
                    })
                    .active(|s| s.bg(t.foreground.to_hsla(0.18)).opacity(0.88))
                    .text_size(px(11.5))
                    .text_color(fg_dim)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.settings.cancel_input();
                            this.apply_theme(Theme::default(), true, window, cx);
                            cx.notify();
                        }),
                    )
                    .child("Reset"),
            )
            .child(
                div()
                    .id("settings-close-btn")
                    .px(px(9.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(t.accent.to_hsla(0.24))
                    .border_1()
                    .border_color(t.accent.to_hsla(0.55))
                    .hover(|s| {
                        s.bg(t.accent.to_hsla(0.36))
                            .border_color(t.accent.to_hsla(0.90))
                    })
                    .active(|s| s.bg(t.accent.to_hsla(0.46)).opacity(0.88))
                    .text_size(px(12.0))
                    .text_color(fg)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            commit_settings_text_input(this, window, cx);
                            this.settings.close();
                            cx.notify();
                        }),
                    )
                    .child("Close"),
            ),
    );

    let body_content: AnyElement = match active_tab {
        SettingsTab::Themes => render_themes_tab(app, cx),
        SettingsTab::WindowShape => render_window_shape_tab(app, cx),
        SettingsTab::Typography => render_typography_tab(app, cx),
        SettingsTab::Shell => render_shell_tab(app, cx),
        SettingsTab::Behavior => render_behavior_tab(app, cx),
        SettingsTab::Colors => render_colors_tab(app, cx),
    };

    let status_bar = app.settings.status_message.as_ref().map(|msg| {
        div()
            .mt(px(4.0))
            .text_size(px(11.5))
            .text_color(accent)
            .child(msg.clone())
    });

    div()
        .id("settings-backdrop")
        .absolute()
        .inset_0()
        .bg(gpui::Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.0,
            a: 0.46 * p,
        })
        .flex()
        .items_center()
        .justify_center()
        .when(app.settings.open, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    commit_settings_text_input(this, window, cx);
                    this.settings.close();
                    cx.notify();
                }),
            )
        })
        .child(
            div()
                .id("settings-modal")
                .mt(px(slide_y))
                .w(px(760.0))
                .h(px(520.0))
                .max_w_full()
                .max_h_full()
                .rounded(px(10.0))
                .bg(panel_bg)
                .border_1()
                .border_color(t.foreground.to_hsla(0.18 * p))
                .overflow_hidden()
                .flex()
                .flex_row()
                .when(app.settings.open, |d| {
                    d.on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                })
                .child(sidebar)
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "settings-content-scroll-{}",
                            active_tab.label()
                        )))
                        .flex_1()
                        .min_h_0()
                        .h_full()
                        .p(px(16.0))
                        .pl(px(16.0 + tab_slide_x))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(div().flex_shrink_0().child(body_content))
                        .children(status_bar)
                        .child(div().h(px(18.0)).flex_shrink_0()),
                ),
        )
        .into_any_element()
}

fn label(text: &str, t: &Theme) -> gpui::Div {
    div()
        .text_size(px(12.5))
        .text_color(t.foreground.to_hsla(0.92))
        .child(text.to_string())
}

fn toggle_pill(
    id: &'static str,
    on: bool,
    app: &SodiumApp,
    on_click: impl Fn(&mut SodiumApp, &mut Window, &mut Context<SodiumApp>) + 'static,
    cx: &mut Context<SodiumApp>,
) -> gpui::Stateful<gpui::Div> {
    let t = &app.theme;
    let pos = app.settings.toggle_progress(id, on).clamp(0.0, 1.0);
    let track_bg = t
        .background
        .blend(t.foreground, 0.14)
        .blend(t.accent, pos * 0.72)
        .to_hsla(0.95);
    let track_border = t
        .foreground
        .blend(t.accent, pos)
        .to_hsla(0.22 + pos * 0.65);
    let knob_bg = t.foreground.blend(Rgb(255, 255, 255), 0.35 + pos * 0.5).to_hsla(0.98);
    let accent_hover = t.accent.to_hsla(0.95);

    div()
        .id(id)
        .w(px(38.0))
        .h(px(20.0))
        .rounded(px(999.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .bg(track_bg)
        .border_1()
        .border_color(track_border)
        .hover(move |s| s.border_color(accent_hover))
        .active(|s| s.opacity(0.84))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.anim_wake_flag
                    .store(true, std::sync::atomic::Ordering::Release);
                on_click(this, window, cx);
            }),
        )
        .child(
            div()
                .ml(px(2.0 + pos * 18.0))
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(999.0))
                .bg(knob_bg),
        )
}

fn step_btn(
    id: String,
    text: &'static str,
    t: &Theme,
    on_click: impl Fn(&mut SodiumApp, &mut Window, &mut Context<SodiumApp>) + 'static,
    cx: &mut Context<SodiumApp>,
) -> gpui::Stateful<gpui::Div> {
    let hover_bg = t.accent.to_hsla(0.22);
    let hover_border = t.accent.to_hsla(0.70);
    let active_bg = t.accent.to_hsla(0.36);
    div()
        .id(SharedString::from(id))
        .px(px(9.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .bg(t.foreground.to_hsla(0.08))
        .border_1()
        .border_color(t.foreground.to_hsla(0.16))
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .active(move |s| s.bg(active_bg).opacity(0.86))
        .text_size(px(12.0))
        .text_color(t.foreground.to_hsla(0.95))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                on_click(this, window, cx);
            }),
        )
        .child(text)
}

fn row_card(t: &Theme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .bg(t.background.blend(t.foreground, 0.04).to_hsla(0.95))
        .border_1()
        .border_color(t.foreground.to_hsla(0.10))
}

fn render_themes_tab(app: &SodiumApp, cx: &mut Context<SodiumApp>) -> AnyElement {
    let t = &app.theme;
    let mut grid = div().flex().flex_wrap().gap(px(8.0));

    for meta in THEME_PRESETS {
        let Some(preview) = Theme::preset(meta.id) else {
            continue;
        };
        let active = t.name.eq_ignore_ascii_case(meta.id);
        let id = meta.id;

        let mut dots = div().flex().gap(px(4.0));
        for swatch in [
            preview.palette[1],
            preview.palette[2],
            preview.palette[3],
            preview.palette[4],
            preview.palette[5],
            preview.palette[6],
        ] {
            dots = dots.child(
                div()
                    .w(px(9.0))
                    .h(px(9.0))
                    .rounded(px(99.0))
                    .bg(swatch.to_hsla(1.0)),
            );
        }

        grid = grid.child(
            div()
                .id(SharedString::from(format!("theme-card-{id}")))
                .w(px(172.0))
                .p(px(9.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(preview.background.to_hsla(1.0))
                .border_2()
                .border_color(if active {
                    preview.accent.to_hsla(1.0)
                } else {
                    preview.foreground.to_hsla(0.16)
                })
                .flex()
                .flex_col()
                .gap(px(6.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        if next.apply_color_preset(id) {
                            this.apply_theme(next, true, window, cx);
                        }
                    }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(preview.foreground.to_hsla(1.0))
                        .child(meta.label),
                )
                .child(dots),
        );
    }

    let custom_themes = crate::config::list_custom_themes();
    for entry in custom_themes {
        let preview = entry.theme;
        let id = entry.id.clone();
        let del_id = entry.id.clone();
        let active = t.name.eq_ignore_ascii_case(&id);

        let mut dots = div().flex().gap(px(4.0));
        for swatch in [
            preview.palette[1],
            preview.palette[2],
            preview.palette[3],
            preview.palette[4],
            preview.palette[5],
            preview.palette[6],
        ] {
            dots = dots.child(
                div()
                    .w(px(9.0))
                    .h(px(9.0))
                    .rounded(px(99.0))
                    .bg(swatch.to_hsla(1.0)),
            );
        }

        grid = grid.child(
            div()
                .id(SharedString::from(format!("custom-theme-card-{id}")))
                .w(px(172.0))
                .p(px(9.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(preview.background.to_hsla(1.0))
                .border_2()
                .border_color(if active {
                    preview.accent.to_hsla(1.0)
                } else {
                    preview.foreground.to_hsla(0.16)
                })
                .flex()
                .flex_col()
                .gap(px(6.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        if next.apply_color_preset(&id) {
                            this.apply_theme(next, true, window, cx);
                        }
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(preview.foreground.to_hsla(1.0))
                                .child(entry.label),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("del-theme-{del_id}")))
                                .px(px(4.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(preview.foreground.to_hsla(0.55))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let _ = crate::config::delete_custom_theme(&del_id);
                                        this.settings.status_message =
                                            Some("Deleted custom theme".into());
                                        cx.notify();
                                    }),
                                )
                                .child("×"),
                        ),
                )
                .child(dots),
        );
    }

    let name_editing = app.settings.active_input == Some(SettingsTextField::CustomThemeName);
    let caret_vis = app.menu_caret_visible();
    let card_border = t.foreground.to_hsla(0.14);

    let save_bar = row_card(t)
        .gap(px(8.0))
        .child(label("Save Current as Theme", t))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("custom-theme-name-input")
                        .w(px(170.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .cursor_text()
                        .bg(t.background.to_hsla(0.95))
                        .border_1()
                        .border_color(if name_editing {
                            t.accent.to_hsla(0.9)
                        } else {
                            card_border
                        })
                        .text_size(px(12.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input
                                    != Some(SettingsTextField::CustomThemeName)
                                {
                                    commit_settings_text_input(this, window, cx);
                                    this.settings
                                        .begin_input(SettingsTextField::CustomThemeName, "");
                                    cx.notify();
                                }
                            }),
                        )
                        .child(if name_editing {
                            render_text_input(
                                &app.settings.input,
                                "Theme name...",
                                t.foreground.to_hsla(1.0),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                caret_vis,
                            )
                        } else {
                            div()
                                .text_color(t.foreground.to_hsla(0.45))
                                .child("Theme name...")
                        }),
                )
                .child(
                    div()
                        .id("save-custom-theme-btn")
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .bg(t.accent.to_hsla(0.28))
                        .border_1()
                        .border_color(t.accent.to_hsla(0.75))
                        .hover(|s| {
                            s.bg(t.accent.to_hsla(0.42))
                                .border_color(t.accent.to_hsla(0.95))
                        })
                        .active(|s| s.bg(t.accent.to_hsla(0.54)).opacity(0.86))
                        .text_size(px(11.5))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input
                                    == Some(SettingsTextField::CustomThemeName)
                                {
                                    commit_settings_text_input(this, window, cx);
                                    cx.notify();
                                } else {
                                    this.settings
                                        .begin_input(SettingsTextField::CustomThemeName, "");
                                    cx.notify();
                                }
                            }),
                        )
                        .child("Save"),
                ),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(save_bar)
        .child(grid)
        .into_any_element()
}

fn render_window_shape_tab(app: &SodiumApp, cx: &mut Context<SodiumApp>) -> AnyElement {
    let t = &app.theme;
    let card_bg = t.background.blend(t.foreground, 0.05).to_hsla(0.95);
    let card_border = t.foreground.to_hsla(0.14);

    let mut shape_row = div().flex().flex_wrap().gap(px(6.0));
    for &shape in WindowShape::ALL {
        let active = t.window_shape == shape;
        shape_row = shape_row.child(
            div()
                .id(SharedString::from(format!("win-shape-{}", shape.id())))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        next.window_shape = shape;
                        next.corner_radius = shape.default_radius();
                        if shape == WindowShape::Native {
                            next.chrome_mode = ChromeMode::Native;
                        } else if next.chrome_mode == ChromeMode::Native {
                            next.chrome_mode = ChromeMode::Frameless;
                        }
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(shape.label()),
        );
    }

    let mut backdrop_row = div().flex().flex_wrap().gap(px(6.0));
    for &bd in WindowBackdrop::ALL {
        let active = t.backdrop == bd;
        backdrop_row = backdrop_row.child(
            div()
                .id(SharedString::from(format!("win-bd-{}", bd.id())))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        next.backdrop = bd;
                        if bd != WindowBackdrop::Opaque && next.opacity > 0.94 {
                            next.opacity = 0.84;
                        } else if bd == WindowBackdrop::Opaque {
                            next.opacity = 1.0;
                        }
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(bd.label()),
        );
    }

    let mut border_row = div().flex().flex_wrap().gap(px(6.0));
    for &bs in BorderStyle::ALL {
        let active = t.border_style == bs;
        border_row = border_row.child(
            div()
                .id(SharedString::from(format!("win-bs-{}", bs.id())))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        next.border_style = bs;
                        if bs != BorderStyle::Hidden && next.border_width < 0.5 {
                            next.border_width = 1.5;
                        }
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(bs.label()),
        );
    }

    let mut chrome_row = div().flex().flex_wrap().gap(px(6.0));
    for &cm in ChromeMode::ALL {
        let active = t.chrome_mode == cm;
        chrome_row = chrome_row.child(
            div()
                .id(SharedString::from(format!("win-cm-{}", cm.id())))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        next.chrome_mode = cm;
                        if cm == ChromeMode::Native {
                            next.window_shape = WindowShape::Native;
                            next.corner_radius = 0.0;
                        }
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(cm.label()),
        );
    }

    let mut dropdown_pos_row = div().flex().flex_wrap().gap(px(6.0));
    for &pos in DropdownPosition::ALL {
        let active = t.dropdown_position == pos;
        dropdown_pos_row = dropdown_pos_row.child(
            div()
                .id(SharedString::from(format!("dd-pos-{}", pos.id())))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        next.dropdown_position = pos;
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(pos.label()),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(div().flex().flex_col().gap(px(5.0)).child(label("Shape", t)).child(shape_row))
        .child(
            row_card(t)
                .child(label("Corner Radius", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("rad-dec".into(), "−", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.corner_radius = (next.corner_radius - 2.0).max(0.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(46.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.0}px", t.corner_radius)))
                        .child(step_btn("rad-inc".into(), "+", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.corner_radius = (next.corner_radius + 2.0).min(48.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(div().flex().flex_col().gap(px(5.0)).child(label("Backdrop", t)).child(backdrop_row))
        .child(
            row_card(t)
                .child(label("Opacity", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("op-dec".into(), "−5%", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.opacity = (next.opacity - 0.05).max(0.25);
                            if next.backdrop == WindowBackdrop::Opaque && next.opacity < 0.99 {
                                next.backdrop = WindowBackdrop::Transparent;
                            }
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(46.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.0}%", t.opacity * 100.0)))
                        .child(step_btn("op-inc".into(), "+5%", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.opacity = (next.opacity + 0.05).min(1.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(label("Border", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(border_row)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(step_btn("bw-dec".into(), "−", t, |this, w, cx| {
                                    let mut next = this.theme.clone();
                                    next.border_width = (next.border_width - 0.5).max(0.0);
                                    this.apply_theme(next, true, w, cx);
                                }, cx))
                                .child(div().w(px(40.0)).text_center().text_size(px(11.5)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.1}px", t.border_width)))
                                .child(step_btn("bw-inc".into(), "+", t, |this, w, cx| {
                                    let mut next = this.theme.clone();
                                    next.border_width = (next.border_width + 0.5).min(6.0);
                                    this.apply_theme(next, true, w, cx);
                                }, cx)),
                        ),
                ),
        )
        .child(
            row_card(t)
                .child(label("Padding", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("pad-dec".into(), "−", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.padding = (next.padding - 2.0).max(0.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(46.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.0}px", t.padding)))
                        .child(step_btn("pad-inc".into(), "+", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.padding = (next.padding + 2.0).min(40.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(div().flex().flex_col().gap(px(5.0)).child(label("Window Frame", t)).child(chrome_row))
        .child(
            row_card(t)
                .child(label("Always on Top", t))
                .child(toggle_pill("toggle-aot", t.always_on_top, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.always_on_top = !next.always_on_top;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(label(&format!("Dropdown Edge ({})", t.dropdown_hotkey), t))
                .child(dropdown_pos_row),
        )
        .child(
            row_card(t)
                .child(label("Dropdown Keybind", t))
                .child(
                    div()
                        .id("dropdown-hotkey-btn")
                        .px(px(11.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .bg(if app.settings.recording_dropdown_hotkey {
                            t.accent.to_hsla(0.32)
                        } else {
                            t.foreground.to_hsla(0.08)
                        })
                        .border_1()
                        .border_color(if app.settings.recording_dropdown_hotkey {
                            t.accent.to_hsla(0.95)
                        } else {
                            t.foreground.to_hsla(0.16)
                        })
                        .text_size(px(11.5))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.settings.cancel_input();
                                this.settings.recording_dropdown_hotkey =
                                    !this.settings.recording_dropdown_hotkey;
                                cx.notify();
                            }),
                        )
                        .child(if app.settings.recording_dropdown_hotkey {
                            "Press shortcut...".to_string()
                        } else {
                            t.dropdown_hotkey.clone()
                        }),
                ),
        )
        .child(
            row_card(t)
                .child(label("Dropdown Size", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("dd-sz-dec".into(), "−5%", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.dropdown_size_percent = next.dropdown_size_percent.saturating_sub(5).max(20);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(46.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{}%", t.dropdown_size_percent)))
                        .child(step_btn("dd-sz-inc".into(), "+5%", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.dropdown_size_percent = (next.dropdown_size_percent + 5).min(90);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(
            row_card(t)
                .child(label("Dropdown Auto-Hide", t))
                .child(toggle_pill("toggle-dd-auto", t.dropdown_autohide, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.dropdown_autohide = !next.dropdown_autohide;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .child(
            row_card(t)
                .child(label("Keep Running in Background", t))
                .child(toggle_pill("toggle-bg-daemon", t.keep_in_background, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.keep_in_background = !next.keep_in_background;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .into_any_element()
}

fn render_typography_tab(app: &SodiumApp, cx: &mut Context<SodiumApp>) -> AnyElement {
    let t = &app.theme;
    let card_bg = t.background.blend(t.foreground, 0.05).to_hsla(0.95);
    let card_border = t.foreground.to_hsla(0.14);

    let mut font_row = div().flex().flex_wrap().gap(px(6.0));
    for &font_name in FONT_PRESETS {
        let active = t.font_family.eq_ignore_ascii_case(font_name);
        font_row = font_row.child(
            div()
                .id(SharedString::from(format!("font-preset-{font_name}")))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.settings.cancel_input();
                        let mut next = this.theme.clone();
                        next.font_family = font_name.to_string();
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(font_name),
        );
    }

    let font_editing = app.settings.active_input == Some(SettingsTextField::FontFamily);
    let caret_vis = app.menu_caret_visible();

    let mut cursor_row = div().flex().flex_wrap().gap(px(6.0));
    for &cs in CursorShape::ALL {
        let active = t.cursor_shape == cs;
        cursor_row = cursor_row.child(
            div()
                .id(SharedString::from(format!("cursor-shape-{}", cs.id())))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        next.cursor_shape = cs;
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(cs.label()),
        );
    }

    let mut trail_row = div().flex().flex_wrap().gap(px(6.0));
    for &ts in CursorTrailStyle::ALL {
        let active = t.cursor_trail_style == ts;
        trail_row = trail_row.child(
            div()
                .id(SharedString::from(format!("cursor-trail-{}", ts.id())))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        let mut next = this.theme.clone();
                        next.cursor_trail_style = ts;
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(ts.label()),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(label("Font Family", t))
                .child(font_row)
                .child(
                    div()
                        .id("font-family-input")
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .cursor_text()
                        .bg(t.background.to_hsla(0.95))
                        .border_1()
                        .border_color(if font_editing { t.accent.to_hsla(0.9) } else { card_border })
                        .text_size(px(12.0))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input != Some(SettingsTextField::FontFamily)
                                {
                                    commit_settings_text_input(this, window, cx);
                                    let cur = this.theme.font_family.clone();
                                    this.settings.begin_input(SettingsTextField::FontFamily, cur);
                                    cx.notify();
                                }
                            }),
                        )
                        .child(if font_editing {
                            render_text_input(
                                &app.settings.input,
                                "Font family...",
                                t.foreground.to_hsla(1.0),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                caret_vis,
                            )
                        } else {
                            div().child(t.font_family.clone())
                        }),
                ),
        )
        .child(
            row_card(t)
                .child(label("Font Size", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("fs-dec".into(), "−", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.font_size = (next.font_size - 1.0).max(8.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(46.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.0}pt", t.font_size)))
                        .child(step_btn("fs-inc".into(), "+", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.font_size = (next.font_size + 1.0).min(36.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(
            row_card(t)
                .child(label("Line Height", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("lh-dec".into(), "−", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.line_height = (((next.line_height - 0.05) * 100.0).round() / 100.0).max(0.95);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(46.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.2}x", t.line_height)))
                        .child(step_btn("lh-inc".into(), "+", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.line_height = (((next.line_height + 0.05) * 100.0).round() / 100.0).min(1.8);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(
            row_card(t)
                .child(label("Ligatures", t))
                .child(toggle_pill("toggle-lig", t.ligatures, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.ligatures = !next.ligatures;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .child(
            row_card(t)
                .child(label("Bold is Bright", t))
                .child(toggle_pill("toggle-bib", t.bold_is_bright, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.bold_is_bright = !next.bold_is_bright;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .child(div().flex().flex_col().gap(px(5.0)).child(label("Cursor", t)).child(cursor_row))
        .child(
            row_card(t)
                .child(label("Cursor Blink", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(toggle_pill("toggle-blink", t.cursor_blink, app, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_blink = !next.cursor_blink;
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(step_btn("bl-dec".into(), "−50ms", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_blink_ms = next.cursor_blink_ms.saturating_sub(50).max(200);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(48.0)).text_center().text_size(px(11.5)).text_color(t.foreground.to_hsla(1.0)).child(format!("{}ms", t.cursor_blink_ms)))
                        .child(step_btn("bl-inc".into(), "+50ms", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_blink_ms = (next.cursor_blink_ms + 50).min(1500);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(label("Cursor Trail", t))
                .child(trail_row),
        )
        .child(
            row_card(t)
                .child(label("Trail Speed", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("tr-dec".into(), "−2", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_trail_speed = (next.cursor_trail_speed - 2.0).max(4.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(44.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.0}", t.cursor_trail_speed)))
                        .child(step_btn("tr-inc".into(), "+2", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_trail_speed = (next.cursor_trail_speed + 2.0).min(50.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(
            row_card(t)
                .child(label("Trail Stretch", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("ts-dec".into(), "−0.2", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_trail_stretch = (((next.cursor_trail_stretch - 0.2) * 10.0).round() / 10.0).max(0.5);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(44.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.1}x", t.cursor_trail_stretch)))
                        .child(step_btn("ts-inc".into(), "+0.2", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_trail_stretch = (((next.cursor_trail_stretch + 0.2) * 10.0).round() / 10.0).min(3.5);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(
            row_card(t)
                .child(label("Trail Opacity", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("to-dec".into(), "−5%", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_trail_opacity = (((next.cursor_trail_opacity - 0.05) * 100.0).round() / 100.0).max(0.10);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(44.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{:.0}%", t.cursor_trail_opacity * 100.0)))
                        .child(step_btn("to-inc".into(), "+5%", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.cursor_trail_opacity = (((next.cursor_trail_opacity + 0.05) * 100.0).round() / 100.0).min(1.0);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .into_any_element()
}

fn render_shell_tab(app: &SodiumApp, cx: &mut Context<SodiumApp>) -> AnyElement {
    let t = &app.theme;
    let card_bg = t.background.blend(t.foreground, 0.05).to_hsla(0.95);
    let card_border = t.foreground.to_hsla(0.14);

    let mut shell_grid = div().flex().flex_wrap().gap(px(6.0));
    for &profile in ShellProfile::ALL {
        let active = t.shell_profile == profile;
        shell_grid = shell_grid.child(
            div()
                .id(SharedString::from(format!("shell-prof-{}", profile.id())))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.25) } else { card_bg })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.85) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.settings.cancel_input();
                        let mut next = this.theme.clone();
                        next.shell_profile = profile;
                        if profile == ShellProfile::Auto {
                            next.shell_path = None;
                        } else if let Some(cmd) = profile.default_command() {
                            next.shell_path = Some(cmd.to_string());
                        }
                        this.apply_theme(next, true, window, cx);
                    }),
                )
                .child(profile.label()),
        );
    }

    let path_editing = app.settings.active_input == Some(SettingsTextField::ShellPath);
    let args_editing = app.settings.active_input == Some(SettingsTextField::ShellArgs);
    let prof_name_ed = app.settings.active_input == Some(SettingsTextField::NewProfileName);
    let prof_cmd_ed = app.settings.active_input == Some(SettingsTextField::NewProfileCommand);
    let prof_args_ed = app.settings.active_input == Some(SettingsTextField::NewProfileArgs);
    let caret_vis = app.menu_caret_visible();

    // Discovered + Custom Terminal Profiles (Ubuntu/WSL, Git Bash, PowerShell 7, CMD, Ark, custom)
    let profiles = crate::config::discover_profiles(t);
    let default_profile_id = crate::config::active_default_profile_id(t, &profiles);
    let (default_name, default_cmd_line) = crate::config::default_profile_summary(t, &profiles);

    let active_default_banner = div()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(t.accent.to_hsla(0.14))
        .border_1()
        .border_color(t.accent.to_hsla(0.60))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(t.accent.to_hsla(1.0))
                                .child("★ ACTIVE DEFAULT"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(t.foreground.to_hsla(1.0))
                                .child(default_name),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(t.foreground.to_hsla(0.68))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(default_cmd_line),
                ),
        );

    let mut profiles_list = div().flex().flex_col().gap(px(5.0)).child(active_default_banner);
    for prof in profiles.into_iter().filter(|p| p.id != "default") {
        let is_default = default_profile_id.as_deref() == Some(prof.id.as_str());
        let prof_open = prof.clone();
        let prof_def = prof.clone();
        let del_slug = prof.id.strip_prefix("custom-").map(str::to_string);
        let cmd_preview = if prof.args.is_empty() {
            prof.command.clone()
        } else {
            format!("{} {}", prof.command, prof.args.join(" "))
        };
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(7.0))
            .bg(if is_default {
                t.accent.to_hsla(0.11)
            } else {
                t.background.blend(t.foreground, 0.04).to_hsla(0.95)
            })
            .border_1()
            .border_color(if is_default {
                t.accent.to_hsla(0.65)
            } else {
                t.foreground.to_hsla(0.10)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(is_default, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(t.accent.to_hsla(1.0))
                                        .child("●"),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.foreground.to_hsla(1.0))
                                    .child(prof.label.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(t.foreground.to_hsla(0.55))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(cmd_preview),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id(SharedString::from(format!("prof-open-{}", prof.id)))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(t.accent.to_hsla(0.24))
                            .border_1()
                            .border_color(t.accent.to_hsla(0.7))
                            .hover(|s| {
                                s.bg(t.accent.to_hsla(0.38))
                                    .border_color(t.accent.to_hsla(0.95))
                            })
                            .active(|s| s.bg(t.accent.to_hsla(0.50)).opacity(0.86))
                            .text_size(px(11.0))
                            .text_color(t.foreground.to_hsla(1.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    commit_settings_text_input(this, window, cx);
                                    this.new_tab_with_profile(&prof_open);
                                    this.settings.close();
                                    cx.notify();
                                }),
                            )
                            .child("Open Tab"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("prof-def-{}", prof.id)))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(if is_default {
                                t.accent.to_hsla(0.32)
                            } else {
                                t.foreground.to_hsla(0.08)
                            })
                            .border_1()
                            .border_color(if is_default {
                                t.accent.to_hsla(0.90)
                            } else {
                                card_border
                            })
                            .hover(move |s| {
                                if is_default {
                                    s.bg(t.accent.to_hsla(0.40))
                                } else {
                                    s.bg(t.foreground.to_hsla(0.16))
                                        .border_color(t.accent.to_hsla(0.65))
                                }
                            })
                            .active(|s| s.opacity(0.84))
                            .text_size(px(11.0))
                            .font_weight(if is_default {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if is_default {
                                t.accent.to_hsla(1.0)
                            } else {
                                t.foreground.to_hsla(0.85)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.settings.cancel_input();
                                    let mut next = this.theme.clone();
                                    next.shell_profile = ShellProfile::Custom;
                                    next.shell_path = Some(prof_def.command.clone());
                                    next.shell_args = prof_def.args.join(" ");
                                    this.settings.status_message =
                                        Some(format!("Default shell set to {}", prof_def.label));
                                    this.apply_theme(next, true, window, cx);
                                }),
                            )
                            .child(if is_default { "★ Default" } else { "Set Default" }),
                    )
                    .when_some(del_slug, |d, slug| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("prof-del-{slug}")))
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .bg(t.foreground.to_hsla(0.08))
                                .hover(|s| s.bg(Rgb(224, 105, 126).to_hsla(0.32)))
                                .active(|s| s.opacity(0.82))
                                .text_size(px(11.0))
                                .text_color(t.foreground.to_hsla(0.7))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let _ = crate::config::delete_custom_profile(&slug);
                                        this.settings.status_message =
                                            Some("Deleted custom profile".into());
                                        cx.notify();
                                    }),
                                )
                                .child("×"),
                        )
                    }),
            );
        profiles_list = profiles_list.child(row);
    }

    // Create custom profile form
    let new_profile_card = div()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(label("Add Custom Profile", t))
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .child(
                    div()
                        .id("new-prof-name")
                        .w(px(140.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .cursor_text()
                        .bg(t.background.to_hsla(0.95))
                        .border_1()
                        .border_color(if prof_name_ed { t.accent.to_hsla(0.9) } else { card_border })
                        .text_size(px(11.5))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input != Some(SettingsTextField::NewProfileName) {
                                    commit_settings_text_input(this, window, cx);
                                    let cur = this.settings.new_profile_name.clone();
                                    this.settings.begin_input(SettingsTextField::NewProfileName, cur);
                                    cx.notify();
                                }
                            }),
                        )
                        .child(if prof_name_ed {
                            render_text_input(
                                &app.settings.input,
                                "Name (e.g. Debian)",
                                t.foreground.to_hsla(1.0),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                caret_vis,
                            )
                        } else if app.settings.new_profile_name.is_empty() {
                            div()
                                .text_color(t.foreground.to_hsla(0.45))
                                .child("Name (e.g. Debian)")
                        } else {
                            div().child(app.settings.new_profile_name.clone())
                        }),
                )
                .child(
                    div()
                        .id("new-prof-cmd")
                        .flex_1()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .cursor_text()
                        .bg(t.background.to_hsla(0.95))
                        .border_1()
                        .border_color(if prof_cmd_ed { t.accent.to_hsla(0.9) } else { card_border })
                        .text_size(px(11.5))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input != Some(SettingsTextField::NewProfileCommand) {
                                    commit_settings_text_input(this, window, cx);
                                    let cur = this.settings.new_profile_command.clone();
                                    this.settings.begin_input(SettingsTextField::NewProfileCommand, cur);
                                    cx.notify();
                                }
                            }),
                        )
                        .child(if prof_cmd_ed {
                            render_text_input(
                                &app.settings.input,
                                "Command (e.g. wsl.exe)",
                                t.foreground.to_hsla(1.0),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                caret_vis,
                            )
                        } else if app.settings.new_profile_command.is_empty() {
                            div()
                                .text_color(t.foreground.to_hsla(0.45))
                                .child("Command (e.g. wsl.exe)")
                        } else {
                            div().child(app.settings.new_profile_command.clone())
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .items_center()
                .child(
                    div()
                        .id("new-prof-args")
                        .flex_1()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .cursor_text()
                        .bg(t.background.to_hsla(0.95))
                        .border_1()
                        .border_color(if prof_args_ed { t.accent.to_hsla(0.9) } else { card_border })
                        .text_size(px(11.5))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input != Some(SettingsTextField::NewProfileArgs) {
                                    commit_settings_text_input(this, window, cx);
                                    let cur = this.settings.new_profile_args.clone();
                                    this.settings.begin_input(SettingsTextField::NewProfileArgs, cur);
                                    cx.notify();
                                }
                            }),
                        )
                        .child(if prof_args_ed {
                            render_text_input(
                                &app.settings.input,
                                "Args (e.g. -d Debian)",
                                t.foreground.to_hsla(1.0),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                caret_vis,
                            )
                        } else if app.settings.new_profile_args.is_empty() {
                            div()
                                .text_color(t.foreground.to_hsla(0.45))
                                .child("Args (e.g. -d Debian)")
                        } else {
                            div().child(app.settings.new_profile_args.clone())
                        }),
                )
                .child(
                    div()
                        .id("new-prof-save-btn")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .bg(t.accent.to_hsla(0.28))
                        .border_1()
                        .border_color(t.accent.to_hsla(0.75))
                        .hover(|s| {
                            s.bg(t.accent.to_hsla(0.42))
                                .border_color(t.accent.to_hsla(0.95))
                        })
                        .active(|s| s.bg(t.accent.to_hsla(0.54)).opacity(0.86))
                        .text_size(px(11.5))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                commit_settings_text_input(this, window, cx);
                                let name = this.settings.new_profile_name.trim().to_string();
                                let cmd = this.settings.new_profile_command.trim().to_string();
                                let args = this.settings.new_profile_args.trim().to_string();
                                match crate::config::save_custom_profile(&name, &cmd, &args, None) {
                                    Ok(_) => {
                                        this.settings.new_profile_name.clear();
                                        this.settings.new_profile_command.clear();
                                        this.settings.new_profile_args.clear();
                                        this.settings.status_message =
                                            Some(format!("Saved profile '{name}'"));
                                    }
                                    Err(e) => {
                                        this.settings.status_message =
                                            Some(format!("Profile error: {e}"));
                                    }
                                }
                                cx.notify();
                            }),
                        )
                        .child("Save Profile"),
                ),
        );

    let win_integration = (cfg!(windows) || cfg!(target_os = "macos")).then(|| {
        let explorer_on = crate::win32::is_explorer_menu_installed();
        let startup_on = crate::win32::is_run_at_startup_enabled();
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(label("System Integration", t));
        if cfg!(windows) {
            section = section.child(
                row_card(t)
                    .child(label("Explorer \"Open in Sodium\" Menu", t))
                    .child(toggle_pill(
                        "toggle-explorer-menu",
                        explorer_on,
                        app,
                        |this, _, cx| {
                            let next = !crate::win32::is_explorer_menu_installed();
                            let exe = std::env::current_exe()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let icon = std::env::current_exe()
                                .ok()
                                .and_then(|p| {
                                    p.parent()
                                        .and_then(|b| b.parent())
                                        .map(|r| r.join("logo.ico"))
                                })
                                .filter(|p| p.is_file())
                                .map(|p| p.to_string_lossy().into_owned());
                            match crate::win32::set_explorer_menu(next, &exe, icon.as_deref()) {
                                Ok(()) => {
                                    this.settings.status_message = Some(if next {
                                        "Added 'Open in Sodium' to Windows Explorer".into()
                                    } else {
                                        "Removed 'Open in Sodium' from Explorer".into()
                                    });
                                }
                                Err(e) => {
                                    this.settings.status_message = Some(format!("Failed: {e}"));
                                }
                            }
                            cx.notify();
                        },
                        cx,
                    )),
            );
        }
        section.child(
            row_card(t)
                .child(label("Start in Background at Login", t))
                .child(toggle_pill(
                    "toggle-run-startup",
                    startup_on,
                    app,
                    |this, _, cx| {
                        let next = !crate::win32::is_run_at_startup_enabled();
                        let exe = std::env::current_exe()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        match crate::win32::set_run_at_startup(next, &exe) {
                            Ok(()) => {
                                this.settings.status_message = Some(if next {
                                    "Sodium will launch in background at login".into()
                                } else {
                                    "Disabled launch at login".into()
                                });
                            }
                            Err(e) => {
                                this.settings.status_message = Some(format!("Failed: {e}"));
                            }
                        }
                        cx.notify();
                    },
                    cx,
                )),
        )
    });

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(label("Terminal Profiles (Ctrl+Shift+O)", t))
                .child(profiles_list),
        )
        .child(new_profile_card)
        .children(win_integration)
        .child(
            row_card(t)
                .child(label("Linux Syntax Mode", t))
                .child(toggle_pill("toggle-linux-syntax", t.linux_syntax_mode, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.linux_syntax_mode = !next.linux_syntax_mode;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .child(div().flex().flex_col().gap(px(5.0)).child(label("Default Shell", t)).child(shell_grid))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(label("Path", t))
                .child(
                    div()
                        .id("shell-path-input")
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .cursor_text()
                        .bg(t.background.to_hsla(0.95))
                        .border_1()
                        .border_color(if path_editing { t.accent.to_hsla(0.9) } else { card_border })
                        .text_size(px(12.0))
                        .text_color(t.foreground.to_hsla(1.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input != Some(SettingsTextField::ShellPath) {
                                    commit_settings_text_input(this, window, cx);
                                    let cur = this.theme.shell_path.clone().unwrap_or_default();
                                    this.settings.begin_input(SettingsTextField::ShellPath, cur);
                                    cx.notify();
                                }
                            }),
                        )
                        .child(if path_editing {
                            render_text_input(
                                &app.settings.input,
                                "auto",
                                t.foreground.to_hsla(1.0),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                caret_vis,
                            )
                        } else {
                            div().child(t.shell_path.clone().unwrap_or_else(|| "auto".into()))
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(label("Args", t))
                .child(
                    div()
                        .id("shell-args-input")
                        .px(px(9.0))
                        .py(px(6.0))
                        .min_h(px(28.0))
                        .rounded(px(6.0))
                        .cursor_text()
                        .bg(t.background.to_hsla(0.95))
                        .border_1()
                        .border_color(if args_editing { t.accent.to_hsla(0.9) } else { card_border })
                        .text_size(px(12.0))
                        .text_color(t.foreground.to_hsla(0.9))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.settings.active_input != Some(SettingsTextField::ShellArgs) {
                                    commit_settings_text_input(this, window, cx);
                                    let cur = this.theme.shell_args.clone();
                                    this.settings.begin_input(SettingsTextField::ShellArgs, cur);
                                    cx.notify();
                                }
                            }),
                        )
                        .child(if args_editing {
                            render_text_input(
                                &app.settings.input,
                                "Arguments...",
                                t.foreground.to_hsla(0.95),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                caret_vis,
                            )
                        } else {
                            div().child(t.shell_args.clone())
                        }),
                ),
        )
        .child(
            div()
                .id("shell-spawn-tab-btn")
                .self_start()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(t.accent.to_hsla(0.26))
                .border_1()
                .border_color(t.accent.to_hsla(0.7))
                .hover(|s| {
                    s.bg(t.accent.to_hsla(0.40))
                        .border_color(t.accent.to_hsla(0.95))
                })
                .active(|s| s.bg(t.accent.to_hsla(0.52)).opacity(0.86))
                .text_size(px(12.0))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        commit_settings_text_input(this, window, cx);
                        this.new_tab();
                        this.settings.close();
                        cx.notify();
                    }),
                )
                .child("Open New Tab"),
        )
        .into_any_element()
}

fn render_behavior_tab(app: &SodiumApp, cx: &mut Context<SodiumApp>) -> AnyElement {
    let t = &app.theme;
    let card_border = t.foreground.to_hsla(0.14);

    let mut sb_row = div().flex().gap(px(5.0));
    for &lines in &[2_000usize, 5_000, 10_000, 25_000, 50_000] {
        let active = t.scrollback_lines == lines;
        sb_row = sb_row.child(
            div()
                .id(SharedString::from(format!("sb-{lines}")))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.28) } else { t.foreground.to_hsla(0.08) })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.8) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, w, cx| {
                        let mut next = this.theme.clone();
                        next.scrollback_lines = lines;
                        this.apply_theme(next, true, w, cx);
                    }),
                )
                .child(format!("{}k", lines / 1000)),
        );
    }

    let mut tab_bar_row = div().flex().gap(px(5.0));
    for &tm in TabBarMode::ALL {
        let active = t.tab_bar_mode == tm;
        tab_bar_row = tab_bar_row.child(
            div()
                .id(SharedString::from(format!("tbm-{}", tm.id())))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .bg(if active { t.accent.to_hsla(0.28) } else { t.foreground.to_hsla(0.08) })
                .border_1()
                .border_color(if active { t.accent.to_hsla(0.8) } else { card_border })
                .text_size(px(11.5))
                .text_color(t.foreground.to_hsla(1.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, w, cx| {
                        let mut next = this.theme.clone();
                        next.tab_bar_mode = tm;
                        this.apply_theme(next, true, w, cx);
                    }),
                )
                .child(tm.label()),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(row_card(t).child(label("Scrollback", t)).child(sb_row))
        .child(
            row_card(t)
                .child(label("Scroll Speed", t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_btn("sc-dec".into(), "−", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.scroll_lines_per_notch =
                                next.scroll_lines_per_notch.saturating_sub(1).max(1);
                            this.apply_theme(next, true, w, cx);
                        }, cx))
                        .child(div().w(px(36.0)).text_center().text_size(px(12.0)).text_color(t.foreground.to_hsla(1.0)).child(format!("{}", t.scroll_lines_per_notch)))
                        .child(step_btn("sc-inc".into(), "+", t, |this, w, cx| {
                            let mut next = this.theme.clone();
                            next.scroll_lines_per_notch = (next.scroll_lines_per_notch + 1).min(15);
                            this.apply_theme(next, true, w, cx);
                        }, cx)),
                ),
        )
        .child(row_card(t).child(label("Tab Bar", t)).child(tab_bar_row))
        .child(
            row_card(t)
                .child(label("Copy on Select", t))
                .child(toggle_pill("toggle-cos", t.copy_on_select, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.copy_on_select = !next.copy_on_select;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .child(
            row_card(t)
                .child(label("Right-Click Paste", t))
                .child(toggle_pill("toggle-rcp", t.right_click_paste, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.right_click_paste = !next.right_click_paste;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .child(
            row_card(t)
                .child(label("Visual Bell", t))
                .child(toggle_pill("toggle-vbell", t.visual_bell, app, |this, w, cx| {
                    let mut next = this.theme.clone();
                    next.visual_bell = !next.visual_bell;
                    this.apply_theme(next, true, w, cx);
                }, cx)),
        )
        .into_any_element()
}

fn render_colors_tab(app: &SodiumApp, cx: &mut Context<SodiumApp>) -> AnyElement {
    let t = &app.theme;
    let card_bg = t.background.blend(t.foreground, 0.05).to_hsla(0.95);
    let card_border = t.foreground.to_hsla(0.14);

    let active_slot = match app.settings.active_input {
        Some(SettingsTextField::HexColor(slot)) => Some(slot),
        _ => None,
    };

    let core_slots = [
        ColorSlot::Background,
        ColorSlot::Foreground,
        ColorSlot::Cursor,
        ColorSlot::Accent,
        ColorSlot::SelectionBg,
    ];

    let mut core_row = div().flex().flex_wrap().gap(px(6.0));
    for slot in core_slots {
        let rgb = get_color_slot(t, slot);
        let selected = active_slot == Some(slot);
        core_row = core_row.child(
            div()
                .id(SharedString::from(format!("cslot-{}", slot.label())))
                .px(px(9.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .bg(card_bg)
                .border_2()
                .border_color(if selected { t.accent.to_hsla(1.0) } else { card_border })
                .flex()
                .items_center()
                .gap(px(7.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        let cur = hex(get_color_slot(&this.theme, slot));
                        this.settings
                            .begin_input(SettingsTextField::HexColor(slot), cur);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(16.0))
                        .h(px(16.0))
                        .rounded(px(4.0))
                        .bg(rgb.to_hsla(1.0))
                        .border_1()
                        .border_color(t.foreground.to_hsla(0.25)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(t.foreground.to_hsla(1.0))
                        .child(slot.label()),
                ),
        );
    }

    let mut ansi_grid = div().flex().flex_wrap().gap(px(5.0));
    for i in 0..16 {
        let slot = ColorSlot::Ansi(i);
        let rgb = t.palette[i];
        let selected = active_slot == Some(slot);
        ansi_grid = ansi_grid.child(
            div()
                .id(SharedString::from(format!("ansi-slot-{i}")))
                .w(px(66.0))
                .p(px(5.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(card_bg)
                .border_2()
                .border_color(if selected { t.accent.to_hsla(1.0) } else { card_border })
                .flex()
                .flex_col()
                .gap(px(3.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        let cur = hex(get_color_slot(&this.theme, slot));
                        this.settings
                            .begin_input(SettingsTextField::HexColor(slot), cur);
                        cx.notify();
                    }),
                )
                .child(div().h(px(14.0)).w_full().rounded(px(3.0)).bg(rgb.to_hsla(1.0)))
                .child(
                    div()
                        .text_size(px(9.5))
                        .text_color(t.foreground.to_hsla(0.72))
                        .child(PALETTE_KEYS[i]),
                ),
        );
    }

    let editor_box = active_slot.map(|slot| {
        let mut swatches = div().flex().flex_wrap().gap(px(5.0));
        for &(name, sw_rgb) in QUICK_COLOR_SWATCHES {
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("qsw-{name}")))
                    .w(px(20.0))
                    .h(px(20.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .bg(sw_rgb.to_hsla(1.0))
                    .border_1()
                    .border_color(t.foreground.to_hsla(0.28))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, w, cx| {
                            let mut next = this.theme.clone();
                            set_color_slot(&mut next, slot, sw_rgb);
                            this.settings.input.set(hex(sw_rgb));
                            this.settings.status_message = None;
                            this.apply_theme(next, true, w, cx);
                        }),
                    ),
            );
        }

        div()
            .p(px(9.0))
            .rounded(px(7.0))
            .bg(t.background.to_hsla(0.95))
            .border_1()
            .border_color(t.accent.to_hsla(0.65))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(&slot.label(), t))
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(card_bg)
                            .text_size(px(12.5))
                            .text_color(t.accent.to_hsla(1.0))
                            .child(render_text_input(
                                &app.settings.input,
                                "#RRGGBB",
                                t.accent.to_hsla(1.0),
                                t.foreground.to_hsla(0.45),
                                t.accent.to_hsla(1.0),
                                t.accent.to_hsla(0.32),
                                app.menu_caret_visible(),
                            )),
                    ),
            )
            .child(swatches)
    });

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(core_row)
        .children(editor_box)
        .child(ansi_grid)
        .into_any_element()
}

/// Live-applies the active Settings text field on every keystroke so edits
/// immediately carry over to all windows, tabs, and menus without requiring Enter.
pub fn sync_live_settings_text_input(
    app: &mut SodiumApp,
    window: &mut Window,
    cx: &mut Context<SodiumApp>,
) {
    let Some(field) = app.settings.active_input else {
        return;
    };
    let val = app.settings.input.text.trim().to_string();
    let mut next = app.theme.clone();
    match field {
        SettingsTextField::CustomThemeName => return,
        SettingsTextField::NewProfileName => {
            app.settings.new_profile_name = app.settings.input.text.clone();
            return;
        }
        SettingsTextField::NewProfileCommand => {
            app.settings.new_profile_command = app.settings.input.text.clone();
            return;
        }
        SettingsTextField::NewProfileArgs => {
            app.settings.new_profile_args = app.settings.input.text.clone();
            return;
        }
        SettingsTextField::FontFamily => {
            // Avoid saving 1-character intermediate edits while backspacing
            // or overwriting with empty; commit on Enter / blur instead.
            return;
        }
        SettingsTextField::ShellPath => {
            if val == app.settings.original_value.trim() {
                return;
            }
            if val.is_empty() {
                next.shell_path = None;
                next.shell_profile = ShellProfile::Auto;
            } else {
                next.shell_path = Some(val);
                next.shell_profile = ShellProfile::Custom;
            }
        }
        SettingsTextField::ShellArgs => {
            next.shell_args = val;
        }
        SettingsTextField::HexColor(slot) => {
            if let Some(rgb) = parse_hex(&val) {
                set_color_slot(&mut next, slot, rgb);
                app.settings.status_message = None;
            } else {
                return;
            }
        }
    }
    app.apply_theme(next, true, window, cx);
}

pub fn commit_settings_text_input(
    app: &mut SodiumApp,
    window: &mut Window,
    cx: &mut Context<SodiumApp>,
) {
    let Some(field) = app.settings.active_input else {
        return;
    };
    let val = app.settings.input.text.trim().to_string();
    let orig = app.settings.original_value.trim().to_string();
    let mut next = app.theme.clone();
    match field {
        SettingsTextField::CustomThemeName => {
            if val.is_empty() {
                app.settings.cancel_input();
                return;
            }
            match crate::config::save_custom_theme(&val, &next) {
                Ok(id) => {
                    next.name = id;
                    app.settings.cancel_input();
                    app.settings.status_message = Some(format!("Saved custom theme '{val}'"));
                    app.apply_theme(next, true, window, cx);
                }
                Err(e) => {
                    app.settings.status_message = Some(format!("Could not save theme: {e}"));
                }
            }
            return;
        }
        SettingsTextField::NewProfileName => {
            app.settings.new_profile_name = val;
            app.settings.cancel_input();
            return;
        }
        SettingsTextField::NewProfileCommand => {
            app.settings.new_profile_command = val;
            app.settings.cancel_input();
            return;
        }
        SettingsTextField::NewProfileArgs => {
            app.settings.new_profile_args = val;
            app.settings.cancel_input();
            return;
        }
        SettingsTextField::FontFamily => {
            if val.is_empty() {
                next.font_family = if orig.is_empty() {
                    Theme::default().font_family
                } else {
                    orig
                };
            } else {
                next.font_family = val;
            }
        }
        SettingsTextField::ShellPath => {
            if val == orig {
                app.settings.cancel_input();
                return;
            }
            if val.is_empty() {
                next.shell_path = None;
                next.shell_profile = ShellProfile::Auto;
            } else {
                next.shell_path = Some(val);
                next.shell_profile = ShellProfile::Custom;
            }
        }
        SettingsTextField::ShellArgs => {
            next.shell_args = val;
        }
        SettingsTextField::HexColor(slot) => {
            if let Some(rgb) = parse_hex(&val) {
                set_color_slot(&mut next, slot, rgb);
            } else {
                app.settings.status_message = Some("Invalid hex (#RRGGBB)".into());
                return;
            }
        }
    }
    app.settings.cancel_input();
    app.apply_theme(next, true, window, cx);
}

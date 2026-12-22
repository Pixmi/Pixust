//! Window chrome: toolbar, tool menus, settings, status bar.
//!
//! The toolbar and the status bar are views of their own, drawn from a
//! snapshot of the editor and cached by GPUI. Drawing a stroke, panning or
//! zooming re-renders the editor but not them, unless what they show changed
//! (the status bar's zoom label, say). They never read the editor while
//! rendering: that would tie their cache to every editor notification.

use gpui::{
    Anchor, AnyView, App, Context, ElementId, Entity, Hsla, IntoElement, KeyDownEvent, KeyUpEvent,
    ModifiersChangedEvent, MouseButton, PromptButton, SharedString, Stateful, StyleRefinement, WeakEntity, Window,
    WindowAppearance, anchored, canvas, deferred, div, prelude::*, px, rgb, svg,
};
use pixust_core::{Tool as PenKind, files::SAVE_EXTS};
use pixust_win::settings::{EditOptions, ThemeMode};

use crate::{
    actions::*,
    assets::icon,
    editor::{Editor, Page},
    i18n::{Prefs, Strings, fill, prefs, tr},
    title_bar::title_bar,
    tools::{self, ActiveTool, Menu, Styles},
};

pub const TOOLBAR_HEIGHT: f32 = 44.0;
pub const STATUS_HEIGHT: f32 = 28.0;

// ---- theme ---------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Theme {
    pub fg: Hsla,
    pub muted: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub canvas: Hsla,
    pub border: Hsla,
    pub panel: Hsla,
    pub accent: Hsla,
    /// Text on the accent colour.
    pub on_accent: Hsla,
    /// Groups on a page.
    pub card: Hsla,
    pub warning: Hsla,
}

/// Dark colours: the user's choice, or the system's.
pub fn is_dark(window: &Window, cx: &App) -> bool {
    match prefs(cx).theme {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    }
}

pub fn theme(window: &Window, cx: &App) -> Theme {
    let c = |hex: u32, a: f32| -> Hsla { Hsla::from(rgb(hex)).opacity(a) };
    if is_dark(window, cx) {
        Theme {
            fg: c(0xFFFFFF, 0.92),
            muted: c(0xFFFFFF, 0.55),
            hover: c(0xFFFFFF, 0.08),
            active: c(0xFFFFFF, 0.14),
            canvas: c(0x000000, 0.25),
            border: c(0xFFFFFF, 0.09),
            panel: c(0x2C2C2C, 1.0),
            accent: c(0x4CA0FF, 1.0),
            on_accent: c(0x00203F, 1.0),
            card: c(0xFFFFFF, 0.04),
            warning: c(0xFFB224, 1.0),
        }
    } else {
        Theme {
            fg: c(0x000000, 0.86),
            muted: c(0x000000, 0.5),
            hover: c(0x000000, 0.05),
            active: c(0x000000, 0.09),
            canvas: c(0x000000, 0.04),
            border: c(0x000000, 0.09),
            panel: c(0xFBFBFB, 1.0),
            accent: c(0x0067C0, 1.0),
            on_accent: c(0xFFFFFF, 1.0),
            card: c(0xFFFFFF, 0.6),
            warning: c(0x9D5D00, 1.0),
        }
    }
}

/// UI font for the current language (CJK fonts differ per language).
pub fn font(cx: &App) -> &'static str {
    prefs(cx).lang.ui_font()
}

/// The window's HWND.
pub fn hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// The window frame and Mica follow our theme, which may differ from the
/// system's.
pub fn apply_title_bar(window: &Window, cx: &App) {
    if let Some(h) = hwnd(window) {
        pixust_win::window::set_dark_title_bar(h, is_dark(window, cx));
    }
}

/// Change preferences, store them and redraw everything with them.
pub fn change_prefs(window: &mut Window, cx: &mut App, f: impl FnOnce(&mut Prefs)) {
    // Another editor may have changed others since we read them.
    let mut p = Prefs::load();
    f(&mut p);
    p.save();
    use_prefs(p, window, cx);
}

fn use_prefs(p: Prefs, window: &mut Window, cx: &mut App) {
    cx.set_global(p);
    apply_title_bar(window, cx);
    // Colours and strings are not entities: cached views must be redrawn.
    window.refresh();
}

/// When the user comes to this window or leaves it.
pub fn watch_activation(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    editor.update(cx, |_, cx| {
        cx.observe_window_activation(window, |e, window, cx| {
            if window.is_window_active() {
                // The daemon may have found an update meanwhile.
                let before = e.update.clone();
                e.refresh_update();
                if e.update != before {
                    cx.notify();
                }
                // Another editor's settings page may have been used.
                let p = Prefs::load();
                if p != prefs(cx) {
                    use_prefs(p, window, cx);
                }
            } else {
                // Its release would go to another window.
                e.set_space(false);
            }
        })
        .detach();
    });
}

/// Track the system theme while the setting follows it.
pub fn watch_appearance(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    editor.update(cx, |_, cx| {
        cx.observe_window_appearance(window, |_, window, _| {
            window.refresh();
            // GPUI sets the title bar from the system theme after this
            // callback; put ours back once it has.
            window.on_next_frame(|w, cx| apply_title_bar(w, cx));
        })
        .detach();
    });
}

// ---- building blocks -------------------------------------------------------

/// Tooltip content.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(window, cx);
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(t.panel)
            .border_1()
            .border_color(t.border)
            .shadow_md()
            .text_xs()
            .text_color(t.fg)
            .font_family(font(cx))
            .child(self.0.clone())
    }
}

fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// An event handler that runs `f` on the editor and redraws it.
fn act<E: 'static>(
    ed: &WeakEntity<Editor>,
    f: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let ed = ed.clone();
    move |_, window, cx| {
        let _ = ed.update(cx, |e, cx| {
            f(e, window, cx);
            cx.notify();
        });
    }
}

/// A square icon button.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon_name: &str,
    tooltip: impl Into<SharedString>,
    active: bool,
    enabled: bool,
    t: Theme,
) -> Stateful<gpui::Div> {
    let tooltip: SharedString = tooltip.into();
    let hover = t.hover;
    div()
        .id(id)
        .size_8()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .when(active, |d| d.bg(t.active))
        .when(enabled, |d| d.hover(move |s| s.bg(hover)))
        .when(!enabled, |d| d.opacity(0.35))
        .when(!tooltip.is_empty(), |d| d.tooltip(tip(tooltip)))
        .child(svg().path(icon(icon_name)).size_4().text_color(t.fg))
}

/// A button with a small chevron: it opens a menu.
fn menu_button(id: impl Into<ElementId>, enabled: bool, t: Theme) -> Stateful<gpui::Div> {
    let hover = t.hover;
    div()
        .id(id)
        .h_8()
        .pl_1p5()
        .pr_0p5()
        .flex()
        .items_center()
        .gap_0p5()
        .rounded_md()
        .when(enabled, |d| d.hover(move |s| s.bg(hover)))
        .when(!enabled, |d| d.opacity(0.35))
}

/// The pencil/highlighter icon: outline in the UI colour, tip in the pen colour.
fn pen_icon(kind: PenKind, color: u32, fg: Hsla) -> impl IntoElement {
    let (body, tip) = match kind {
        PenKind::Pencil => ("pencil", "pencil-tip"),
        PenKind::Highlighter => ("highlighter", "highlighter-tip"),
    };
    div()
        .relative()
        .size_5()
        .child(svg().path(icon(body)).absolute().size_full().text_color(fg))
        .child(svg().path(icon(tip)).absolute().size_full().text_color(rgb(color)))
}

fn separator(t: Theme) -> impl IntoElement {
    div().w(px(1.)).h_5().mx_1p5().bg(t.border)
}

fn panel(t: Theme, cx: &App) -> gpui::Div {
    div()
        .mt_1()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_lg()
        .bg(t.panel)
        .border_1()
        .border_color(t.border)
        .text_xs()
        .text_color(t.muted)
        .font_family(font(cx))
}

/// A popup under its button, closed by a click outside it.
fn popup(ed: &WeakEntity<Editor>, anchor: Anchor, body: gpui::Div) -> impl IntoElement {
    deferred(
        anchored()
            .anchor(anchor)
            .snap_to_window_with_margin(px(8.))
            .child(body.occlude().on_mouse_down_out(act(ed, |e, _, _| e.close_menu_from_outside()))),
    )
    .priority(1)
}

/// One line of a menu list.
fn menu_row(id: impl Into<ElementId>, label: impl Into<SharedString>, t: Theme) -> Stateful<gpui::Div> {
    let hover = t.hover;
    div()
        .id(id)
        .px_2()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .text_color(t.fg)
        .whitespace_nowrap()
        .hover(move |s| s.bg(hover))
        .child(label.into())
}

fn menu_line(t: Theme) -> impl IntoElement {
    div().h(px(1.)).mx_2().my_1().bg(t.border)
}

/// A save format with the quality it will be written at.
pub fn format_label(ext: &str, o: &EditOptions, tr: &Strings) -> String {
    let name = tr.format_name(ext);
    let quality = |q: u8| format!("{name} · {}", fill(tr.quality, &[&q.to_string()]));
    match ext {
        "jpg" | "jpeg" => quality(o.jpeg_quality),
        "webp" if o.webp_lossy => quality(o.webp_quality),
        "webp" => format!("{name} · {}", tr.lossless),
        _ => name.into(),
    }
}

// ---- toolbar -----------------------------------------------------------------

/// What the toolbar shows.
#[derive(Clone, PartialEq)]
pub struct ToolbarState {
    has: bool,
    tool: ActiveTool,
    styles: Styles,
    menu: Option<Menu>,
    crop_size: Option<(u32, u32)>,
    index: Option<usize>,
    count: usize,
    can_undo: bool,
    can_redo: bool,
    capturing: bool,
    update: Option<SharedString>,
}

/// What the status bar shows.
#[derive(Clone, PartialEq)]
pub struct StatusState {
    has: bool,
    name: Option<SharedString>,
    size: Option<(u32, u32)>,
    dirty: bool,
    status: SharedString,
    /// For an animation: is it playing?
    playing: Option<bool>,
    /// Logical zoom; the label multiplies by the window's scale.
    zoom: f32,
}

impl Editor {
    pub fn toolbar_state(&self) -> ToolbarState {
        ToolbarState {
            has: self.has_image(),
            tool: self.tool,
            styles: self.styles,
            menu: self.menu,
            crop_size: self.crop_size(),
            index: self.index(),
            count: self.siblings.len(),
            can_undo: self.doc.can_undo(),
            can_redo: self.doc.can_redo(),
            capturing: self.capturing,
            update: self.update.clone(),
        }
    }

    pub fn status_state(&self) -> StatusState {
        StatusState {
            has: self.has_image(),
            name: self.file_name(),
            size: self.output_size(),
            dirty: self.is_unsaved(),
            playing: self.playing(),
            status: self.status.clone(),
            zoom: self.view.zoom,
        }
    }
}

pub struct Toolbar {
    ed: WeakEntity<Editor>,
    s: ToolbarState,
}

pub struct StatusBar {
    ed: WeakEntity<Editor>,
    s: StatusState,
}

/// The editor's chrome views.
pub struct Chrome {
    pub toolbar: Entity<Toolbar>,
    pub status: Entity<StatusBar>,
}

impl Chrome {
    /// Cached elements of fixed height (a cached view needs a definite size).
    pub fn toolbar_element(&self) -> impl IntoElement {
        self.toolbar.clone().cached(StyleRefinement::default().w_full().h(px(TOOLBAR_HEIGHT)).flex_none())
    }

    pub fn status_element(&self) -> impl IntoElement {
        self.status.clone().cached(StyleRefinement::default().w_full().h(px(STATUS_HEIGHT)).flex_none())
    }
}

/// Create the chrome views and keep their snapshots current. They are only
/// notified when their snapshot changes.
pub fn attach(editor: &Entity<Editor>, cx: &mut App) {
    let ed = editor.downgrade();
    let (ts, ss) = {
        let e = editor.read(cx);
        (e.toolbar_state(), e.status_state())
    };
    let toolbar = cx.new(|_| Toolbar { ed: ed.clone(), s: ts });
    let status = cx.new(|_| StatusBar { ed, s: ss });
    let (tb, sb) = (toolbar.clone(), status.clone());
    cx.observe(editor, move |editor, cx| {
        let (ts, ss) = {
            let e = editor.read(cx);
            (e.toolbar_state(), e.status_state())
        };
        tb.update(cx, |v, cx| {
            if v.s != ts {
                v.s = ts;
                cx.notify();
            }
        });
        sb.update(cx, |v, cx| {
            if v.s != ss {
                v.s = ss;
                cx.notify();
            }
        });
    })
    .detach();
    editor.update(cx, |e, _| e.chrome = Some(Chrome { toolbar, status }));
}

impl Toolbar {
    /// A tool button that opens its menu (pencil, highlighter, shapes).
    fn menu_tool_button(&self, menu: Menu, t: Theme, tr: &'static Strings, cx: &App) -> impl IntoElement {
        let s = &self.s;
        let (tool, label, id) = match menu {
            Menu::Pencil => (ActiveTool::Pen(PenKind::Pencil), tr.pencil, "tool-pencil"),
            Menu::Highlighter => (ActiveTool::Pen(PenKind::Highlighter), tr.highlighter, "tool-hl"),
            _ => (ActiveTool::Shape, tr.shapes, "tool-shape"),
        };
        let style = s.styles.get(menu);
        let icon_el = match menu {
            Menu::Pencil => pen_icon(PenKind::Pencil, style.color, t.fg).into_any_element(),
            Menu::Highlighter => pen_icon(PenKind::Highlighter, style.color, t.fg).into_any_element(),
            _ => div()
                .relative()
                .size_5()
                .flex()
                .flex_col()
                .items_center()
                .child(svg().path(icon(tools::shape_icon(s.styles.shape_kind))).size_4().text_color(t.fg))
                .child(div().mt(px(1.)).w_4().h(px(2.5)).rounded_full().bg(rgb(style.color)))
                .into_any_element(),
        };
        let button = menu_button(id, true, t)
            .when(s.tool == tool, |d| d.bg(t.active))
            .when(s.menu != Some(menu), |d| d.tooltip(tip(label)))
            .child(icon_el)
            .child(svg().path(icon("chevron-down")).size_3().text_color(t.muted))
            .on_click(act(&self.ed, move |e, _, _| e.tool_button(tool, menu)));

        div().child(button).when(s.menu == Some(menu), |d| d.child(self.tool_menu(menu, t, tr, cx)))
    }

    fn tool_menu(&self, menu: Menu, t: Theme, tr: &'static Strings, cx: &App) -> impl IntoElement {
        let spec = menu.spec();
        let styles = self.s.styles;
        let style = styles.get(menu);
        let opacity = if menu == Menu::Highlighter { 0.55 } else { 1.0 };

        let swatches = spec.palette.iter().map(|&c| {
            div()
                .id(("swatch", c as usize))
                .size_7()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if c == style.color { t.accent } else { gpui::transparent_black() })
                .child(div().size_5().rounded_full().bg(rgb(c)).border_1().border_color(t.border))
                .on_click(act(&self.ed, move |e, _, _| e.styles.get_mut(menu).color = c))
        });
        let (active, hover) = (t.active, t.hover);
        let widths = spec.widths.iter().enumerate().map(|(i, &w)| {
            let d = (w * 1.3 + 2.0).clamp(4.0, 24.0);
            div()
                .id(("width", i))
                .size_8()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .when((w - style.width).abs() < 0.01, |e| e.bg(active))
                .hover(move |s| s.bg(hover))
                .child(div().size(px(d)).rounded_full().bg(Hsla::from(rgb(style.color)).opacity(opacity)))
                .on_click(act(&self.ed, move |e, _, _| e.styles.get_mut(menu).width = w))
        });

        let mut body = panel(t, cx).w(px(4.0 * 28.0 + 3.0 * 8.0 + 24.0 + 2.0));
        if menu == Menu::Shape {
            let kinds = tools::SHAPE_KINDS.iter().map(|&(kind, icon_name)| {
                icon_button(("shape", kind as usize), icon_name, tr.shape_kind(kind), styles.shape_kind == kind, true, t)
                    .on_click(act(&self.ed, move |e, _, _| {
                        e.styles.shape_kind = kind;
                        e.set_tool(ActiveTool::Shape);
                    }))
            });
            body = body.child(tr.shape).child(div().flex().gap_1().children(kinds));
        }
        body = body
            .child(tr.color)
            .child(div().flex().flex_wrap().gap_2().children(swatches.collect::<Vec<_>>()))
            .child(tr.width)
            .child(div().flex().gap_1().children(widths.collect::<Vec<_>>()));
        if menu == Menu::Shape {
            body = body.child(div().text_color(t.muted).child(tr.shift_hint));
        }
        popup(&self.ed, Anchor::TopLeft, body)
    }

    fn save_button(&self, t: Theme, tr: &'static Strings, cx: &App) -> impl IntoElement {
        let has = self.s.has;
        let open = self.s.menu == Some(Menu::Save);
        let button = menu_button("save", true, t)
            .when(!open, |d| d.tooltip(tip(tr.save)))
            .child(svg().path(icon("save")).size_4().text_color(t.fg))
            .child(svg().path(icon("chevron-down")).size_3().text_color(t.muted))
            .on_click(act(&self.ed, |e, _, _| e.toggle_menu(Menu::Save)));
        let menu = open.then(|| {
            let o = prefs(cx).edit;
            let mut body = panel(t, cx).p_1().gap_0().min_w(px(200.));
            if has {
                let formats = SAVE_EXTS.iter().map(|&ext| {
                    let label = fill(tr.save_as, &[&format_label(ext, &o, tr)]);
                    menu_row(SharedString::from(format!("fmt-{ext}")), label, t).on_click(act(&self.ed, move |e, w, cx| {
                        e.menu = None;
                        e.save_as(ext, w, cx);
                    }))
                });
                body = body
                    .child(menu_row("save-over", tr.save_over, t).on_click(act(&self.ed, |e, w, cx| {
                        e.menu = None;
                        e.save(w, cx);
                    })))
                    .child(menu_line(t))
                    .children(formats.collect::<Vec<_>>())
                    .child(menu_line(t));
            }
            body = body.child(
                menu_row("batch", tr.batch_menu, t).on_click(act(&self.ed, |e, w, cx| e.open_batch(Vec::new(), w, cx))),
            );
            popup(&self.ed, Anchor::TopRight, body)
        });
        div().child(button).children(menu)
    }
}

impl Render for Toolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::render("toolbar");
        let t = theme(window, cx);
        let tr = tr(cx);
        let s = &self.s;
        let ed = &self.ed;
        let has = s.has;
        let (idx, n) = (s.index, s.count);

        let mut bar = div()
            .size_full()
            .px_2()
            .flex()
            .items_center()
            .gap_0p5()
            .border_b_1()
            .border_color(t.border)
            .child(
                icon_button("capture", "capture", tr.capture, false, !s.capturing, t)
                    .when(!s.capturing, |d| d.on_click(act(ed, |e, w, cx| e.capture(w, cx)))),
            )
            .child(icon_button("open", "open", tr.open, false, true, t).on_click(act(ed, |e, w, cx| e.open_dialog(w, cx))))
            .child(separator(t));

        if s.tool == ActiveTool::Crop {
            let size = s.crop_size.map(|(w, h)| format!("{w} × {h}")).unwrap_or_default();
            bar = bar
                .child(div().px_2().text_sm().text_color(t.fg).child(tr.crop_title))
                .child(div().px_1().text_sm().text_color(t.fg).child(size))
                .child(div().px_2().text_sm().text_color(t.muted).child(tr.crop_drag_hint))
                .child(div().w_2())
                .child(icon_button("crop-apply", "check", tr.apply, false, true, t).on_click(act(ed, |e, _, _| e.apply_crop())))
                .child(
                    icon_button("crop-cancel", "close", tr.cancel, false, true, t)
                        .on_click(act(ed, |e, _, _| e.set_tool(ActiveTool::Hand))),
                );
        } else {
            bar = bar
                .child(
                    icon_button("tool-hand", "hand", tr.hand, s.tool == ActiveTool::Hand, has, t)
                        .on_click(act(ed, |e, _, _| e.set_tool(ActiveTool::Hand))),
                )
                .child(self.menu_tool_button(Menu::Pencil, t, tr, cx))
                .child(self.menu_tool_button(Menu::Highlighter, t, tr, cx))
                .child(self.menu_tool_button(Menu::Shape, t, tr, cx))
                .child(
                    icon_button("tool-crop", "crop", tr.crop, false, has, t)
                        .on_click(act(ed, |e, _, _| e.set_tool(ActiveTool::Crop))),
                )
                .child(separator(t))
                .child(
                    icon_button("rot-ccw", "rotate-ccw", tr.rotate_ccw, false, has, t)
                        .on_click(act(ed, |e, _, _| e.rotate(false))),
                )
                .child(icon_button("rot-cw", "rotate-cw", tr.rotate_cw, false, has, t).on_click(act(ed, |e, _, _| e.rotate(true))))
                .child(icon_button("flip", "flip", tr.flip, false, has, t).on_click(act(ed, |e, _, _| e.flip())))
                .child(separator(t))
                .child(
                    icon_button("undo", "undo", tr.undo, false, s.can_undo, t)
                        .on_click(act(ed, |e, w, cx| e.undo(&Undo, w, cx))),
                )
                .child(
                    icon_button("redo", "redo", tr.redo, false, s.can_redo, t)
                        .on_click(act(ed, |e, w, cx| e.redo(&Redo, w, cx))),
                );
        }

        bar.child(div().flex_1())
            .child(
                icon_button("prev", "prev", tr.prev, false, idx.is_some_and(|i| i > 0), t)
                    .on_click(act(ed, |e, w, cx| e.navigate(-1, w, cx))),
            )
            .when_some(idx, |d, i| d.child(div().px_1().text_xs().text_color(t.muted).child(format!("{} / {n}", i + 1))))
            .child(
                icon_button("next", "next", tr.next, false, idx.is_some_and(|i| i + 1 < n), t)
                    .on_click(act(ed, |e, w, cx| e.navigate(1, w, cx))),
            )
            .child(separator(t))
            .child(icon_button("copy", "copy", tr.copy, false, has, t).on_click(act(ed, |e, _, cx| e.copy(cx))))
            .child(self.save_button(t, tr, cx))
            .child(separator(t))
            .child(
                match &s.update {
                    None => icon_button("settings", "settings", tr.settings_tip, false, true, t),
                    // A newer version: a mark on the button, and the tooltip says what.
                    Some(v) => icon_button("settings", "settings", fill(tr.update_tip, &[v]), false, true, t).relative().child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .right(px(1.))
                            .size(px(12.))
                            .rounded_full()
                            .bg(t.accent)
                            .text_color(t.on_accent)
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("!"),
                    ),
                }
                .on_click(act(ed, |e, w, cx| e.open_settings(w, cx))),
            )
    }
}

impl Render for StatusBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::render("status");
        let t = theme(window, cx);
        let tr = tr(cx);
        let s = &self.s;
        let ed = &self.ed;
        let zoom_pct = (s.zoom * window.scale_factor() * 100.0).round();
        let hover = t.hover;
        let small = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_1p5()
                .h_5()
                .flex()
                .items_center()
                .rounded_sm()
                .whitespace_nowrap()
                .hover(move |s| s.bg(hover))
                .child(label)
        };
        let mut bar = div()
            .size_full()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .text_xs()
            .text_color(t.muted)
            .border_t_1()
            .border_color(t.border);
        if let Some(name) = &s.name {
            bar = bar.child(div().text_color(t.fg).child(name.clone()));
        }
        if let Some((w, h)) = s.size {
            bar = bar.child(format!("{w} × {h}"));
        }
        if s.dirty {
            bar = bar.child(tr.edited);
        }
        bar = bar.child(div().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().child(s.status.clone()));
        if let Some(playing) = s.playing {
            bar = bar.child(
                small("play", if playing { tr.pause } else { tr.play }).on_click(act(ed, |e, _, cx| e.toggle_play(cx))),
            );
        }
        if s.has {
            bar = bar
                .child(small("zoom-out", "−").on_click(act(ed, |e, _, _| {
                    let z = e.view.zoom;
                    e.zoom_to(z / 1.25);
                })))
                .child(div().w(px(40.)).flex().justify_center().child(format!("{zoom_pct}%")))
                .child(small("zoom-in", "+").on_click(act(ed, |e, _, _| {
                    let z = e.view.zoom;
                    e.zoom_to(z * 1.25);
                })))
                .child(small("zoom-fit", tr.fit).on_click(act(ed, |e, w, _| e.fit(w))))
                .child(small("zoom-100", "1:1").on_click(act(ed, |e, w, _| {
                    let s = w.scale_factor();
                    e.zoom_to(1.0 / s);
                })));
        }
        bar
    }
}

// ---- editor --------------------------------------------------------------------

impl Editor {
    fn empty_state(&self, t: Theme, tr: &'static Strings, cx: &mut Context<Self>) -> impl IntoElement {
        let hover = t.active;
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_4()
                .py_1p5()
                .rounded_md()
                .bg(t.hover)
                .text_color(t.fg)
                .hover(move |s| s.bg(hover))
                .child(label)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .text_color(t.muted)
            .child(svg().path(icon("open")).size_10().text_color(t.muted))
            .child(tr.drop_here)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button("empty-open", tr.open_button).on_click(cx.listener(|this, _, w, cx| this.open_dialog(w, cx))))
                    .when(!self.capturing, |d| {
                        d.child(
                            button("empty-capture", tr.capture_button)
                                .on_click(cx.listener(|this, _, w, cx| this.capture(w, cx))),
                        )
                    }),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::render("editor");
        let t = theme(window, cx);
        let tr = tr(cx);
        let title = self.file_name().map_or("Pixust".into(), |n| format!("{n} - Pixust").into());
        // Not a cached view: GPUI forgets the window buttons of a reused one.
        let title_bar = title_bar(title, t, window, cx, true);
        if let Some(page) = &self.page {
            let page = match page {
                Page::Settings(p) => p.clone().into_any_element(),
                Page::Batch(p) => p.clone().into_any_element(),
            };
            return div()
                .size_full()
                .flex()
                .flex_col()
                .font_family(font(cx))
                .text_color(t.fg)
                .child(title_bar)
                .child(div().flex_1().min_h_0().w_full().child(page))
                .into_any_element();
        }
        let entity = cx.entity();
        let has = self.has_image();

        let canvas_area = div()
            .id("canvas")
            .flex_1()
            .relative()
            .overflow_hidden()
            .bg(t.canvas)
            .when(has, |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, cx| {
                            entity.update(cx, |this, cx| this.paint_canvas(bounds, window, cx));
                        },
                    )
                    .size_full(),
                )
            })
            .when(!has, |d| d.child(self.empty_state(t, tr, cx)))
            .map(|d| match self.tool {
                _ if !has => d,
                _ if self.is_dragging() && self.tool == ActiveTool::Hand => d.cursor_grabbing(),
                ActiveTool::Hand => d.cursor_grab(),
                ActiveTool::Crop => d.cursor(self.crop_grip.cursor(self.is_dragging())),
                _ => d.cursor_crosshair(),
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_down))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, w, cx| {
                this.on_drop_paths(paths, w, cx);
                cx.notify();
            }));

        div()
            .key_context("Editor")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Open, w, cx| this.open_dialog(w, cx)))
            .on_action(cx.listener(|this, _: &Capture, w, cx| this.capture(w, cx)))
            .on_action(cx.listener(|this, _: &Save, w, cx| {
                this.save(w, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SaveAs, w, cx| this.save_copy(w, cx)))
            .on_action(cx.listener(|this, _: &Paste, w, cx| {
                this.paste(w, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &RemoveAnnotation, _, cx| {
                this.delete_selected();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Settings, w, cx| {
                this.open_settings(w, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                this.copy(cx);
                cx.notify();
            }))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(|this, _: &FitView, w, cx| {
                this.fit(w);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ActualSize, w, cx| {
                let s = w.scale_factor();
                this.zoom_to(1.0 / s);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                let z = this.view.zoom;
                this.zoom_to(z * 1.25);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                let z = this.view.zoom;
                this.zoom_to(z / 1.25);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Prev, w, cx| this.navigate(-1, w, cx)))
            .on_action(cx.listener(|this, _: &Next, w, cx| this.navigate(1, w, cx)))
            .on_action(cx.listener(|this, _: &First, w, cx| this.navigate(isize::MIN, w, cx)))
            .on_action(cx.listener(|this, _: &Last, w, cx| this.navigate(isize::MAX, w, cx)))
            .on_action(cx.listener(|this, _: &HandTool, _, cx| {
                this.set_tool(ActiveTool::Hand);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PencilTool, _, cx| {
                this.set_tool(ActiveTool::Pen(PenKind::Pencil));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &HighlighterTool, _, cx| {
                this.set_tool(ActiveTool::Pen(PenKind::Highlighter));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShapeTool, _, cx| {
                this.set_tool(ActiveTool::Shape);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CropTool, _, cx| {
                if this.has_image() {
                    this.set_tool(ActiveTool::Crop);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &RotateCw, _, cx| {
                this.rotate(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &RotateCcw, _, cx| {
                this.rotate(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FlipH, _, cx| {
                this.flip();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                this.escape();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Confirm, _, cx| {
                this.apply_crop();
                cx.notify();
            }))
            .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _, _| {
                this.set_modifiers(ev.modifiers.shift);
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                let m = ev.keystroke.modifiers;
                match ev.keystroke.key.as_str() {
                    "space" => this.set_space(true),
                    // Delete: a selected mark, else the image (to the Recycle Bin);
                    // Shift+Delete: the image, for good. Here and not as key
                    // bindings, to tell the key held down: that must not go on to
                    // delete the images after.
                    "delete" if !ev.is_held && !(m.control || m.alt || m.platform || m.function) => {
                        if m.shift {
                            this.delete_file(true, w, cx);
                        } else if this.has_selection() {
                            this.delete_selected();
                        } else {
                            this.delete_file(false, w, cx);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .on_key_up(cx.listener(|this, ev: &KeyUpEvent, _, _| {
                if ev.keystroke.key == "space" {
                    this.set_space(false);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .font_family(font(cx))
            .text_color(t.fg)
            .child(title_bar)
            .children(self.chrome.as_ref().map(Chrome::toolbar_element))
            .child(canvas_area)
            .children(self.chrome.as_ref().map(Chrome::status_element))
            .into_any_element()
    }
}

/// Buttons of the "discard unsaved edits?" prompt.
pub fn prompt_buttons(tr: &'static Strings) -> [PromptButton; 2] {
    [PromptButton::new(tr.discard), PromptButton::cancel(tr.cancel_button)]
}

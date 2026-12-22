//! The settings page. Every change applies and is stored at once.

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, FocusHandle, IntoElement, KeyDownEvent, MouseButton, PathPromptOptions, SharedString, Stateful, WeakEntity, Window,
    anchored, deferred, div, point, prelude::*, px, svg,
};
use pixust_win::{
    assoc,
    settings::{self, DaemonStatus, EditOptions, Hotkey, HotkeyOptions, Lang, ThemeMode},
    update,
};

use crate::{
    assets::icon,
    editor::Editor,
    i18n::{Strings, fill, prefs, tr},
    ui::{self, Theme},
};

pub struct SettingsPage {
    ed: WeakEntity<Editor>,
    pub focus: FocusHandle,
    hotkeys: HotkeyOptions,
    /// `None`: the daemon is not running.
    daemon: Option<DaemonStatus>,
    /// Waiting for the user to press the new hotkey.
    recording: bool,
    /// The last combination pressed cannot be used.
    rejected: bool,
    autostart: bool,
    registered: bool,
    /// The chosen screenshots folder; `None`: the default.
    save_folder: Option<PathBuf>,
    error: Option<SharedString>,
    update: UpdateState,
    check_updates: bool,
}

/// Where the "Updates" row is.
#[derive(Clone)]
enum UpdateState {
    Idle,
    Checking,
    Latest,
    Available(String),
    Installing(String),
    /// Installed; this window still runs the old version.
    Installed(String),
    CheckFailed(SharedString),
    InstallFailed(String, SharedString),
}

impl UpdateState {
    /// An update this process is making or made, else what the last check
    /// found, as the daemon or the page stored it.
    fn stored() -> Self {
        match update::progress() {
            Some((v, false)) => Self::Installing(v),
            Some((v, true)) => Self::Installed(v),
            None => update::stored().map_or(Self::Idle, Self::Available),
        }
    }
}

/// An update error in the user's language.
fn update_error(e: &update::Error, tr: &'static Strings) -> SharedString {
    match e {
        update::Error::System(m) => m.clone().into(),
        update::Error::Http(code) => fill(tr.update_err_http, &[&code.to_string()]).into(),
        update::Error::BadAnswer => tr.update_err_answer.into(),
        update::Error::Checksum => tr.update_err_checksum.into(),
        update::Error::Signature => tr.update_err_signature.into(),
        update::Error::Installer(code) => {
            fill(tr.update_err_installer, &[&code.map_or("?".into(), |c| c.to_string())]).into()
        }
        update::Error::Busy => tr.update_err_busy.into(),
    }
}

/// The program next to ours, if it is there.
pub fn daemon_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name(pixust_win::install::DAEMON);
    exe.is_file().then_some(exe)
}

fn autostarts() -> bool {
    daemon_exe().is_some_and(|exe| settings::autostarts(&exe))
}

fn is_registered() -> bool {
    std::env::current_exe().is_ok_and(|exe| assoc::is_registered(assoc::SOFTWARE, &exe))
}

impl SettingsPage {
    pub fn new(ed: WeakEntity<Editor>, cx: &mut Context<Self>) -> Self {
        Self {
            ed,
            focus: cx.focus_handle(),
            hotkeys: HotkeyOptions::load(),
            daemon: settings::notify_daemon(),
            recording: false,
            rejected: false,
            autostart: autostarts(),
            registered: is_registered(),
            save_folder: settings::save_folder(),
            error: None,
            update: UpdateState::stored(),
            check_updates: settings::check_updates(),
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.ed.update(cx, |e, cx| e.close_page(window, cx));
    }

    fn set_hotkeys(&mut self, h: HotkeyOptions) {
        self.hotkeys = h;
        h.save();
        self.daemon = settings::notify_daemon();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.key == "escape" {
            if self.recording {
                self.recording = false;
                self.rejected = false;
            } else {
                self.close(window, cx);
            }
            cx.notify();
            return;
        }
        if !self.recording || ev.is_held {
            return;
        }
        // Ctrl and friends alone arrive as modifier changes, not as keys.
        let m = k.modifiers;
        match Hotkey::typed(m.control, m.alt, m.shift, &k.key).filter(|_| !m.platform) {
            Some(custom) => {
                self.recording = false;
                self.rejected = false;
                self.set_hotkeys(HotkeyOptions { custom, ..self.hotkeys });
            }
            None => self.rejected = true,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn start_daemon(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let Some(exe) = daemon_exe() else {
            self.error = Some(tr(cx).daemon_missing.into());
            return;
        };
        if let Err(e) = std::process::Command::new(exe).spawn() {
            self.error = Some(e.to_string().into());
            return;
        }
        cx.spawn(async move |this, cx| {
            // It needs a moment to create its window.
            for _ in 0..20 {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                let Ok(up) = this.update(cx, |p, cx| {
                    p.daemon = settings::notify_daemon();
                    cx.notify();
                    p.daemon.is_some()
                }) else {
                    return;
                };
                if up {
                    return;
                }
            }
        })
        .detach();
    }

    fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        if self.autostart {
            settings::set_autostart(None);
        } else {
            match daemon_exe() {
                Some(exe) => settings::set_autostart(Some(&exe)),
                None => self.error = Some(tr(cx).daemon_missing.into()),
            }
        }
        self.autostart = autostarts();
    }

    fn toggle_registered(&mut self) {
        self.error = None;
        if self.registered {
            assoc::unregister(assoc::SOFTWARE, assoc::EXTS);
        } else if let Ok(exe) = std::env::current_exe()
            && let Err(e) = assoc::register(assoc::SOFTWARE, &exe, assoc::EXTS)
        {
            self.error = Some(e.into());
        }
        self.registered = is_registered();
    }

    fn set_save_folder(&mut self, dir: Option<PathBuf>) {
        settings::set_save_folder(dir.as_deref());
        self.save_folder = settings::save_folder();
    }

    fn ask_save_folder(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await {
                let _ = this.update(cx, |p, cx| {
                    p.set_save_folder(paths.pop());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn check_now(&mut self, cx: &mut Context<Self>) {
        self.update = UpdateState::Checking;
        let work = cx.background_spawn(async { update::check_and_store() });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |p, cx| {
                p.update = match found {
                    // Found now or by an earlier check: either way it is stored.
                    Ok(_) => match UpdateState::stored() {
                        UpdateState::Idle => UpdateState::Latest,
                        s => s,
                    },
                    Err(e) => UpdateState::CheckFailed(update_error(&e, tr(cx))),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn install_update(&mut self, version: String, cx: &mut Context<Self>) {
        self.update = UpdateState::Installing(version.clone());
        let v = version.clone();
        let work = cx.background_spawn(async move { update::install(&v) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |p, cx| {
                p.update = match result {
                    Ok(()) => UpdateState::Installed(version),
                    Err(e) => UpdateState::InstallFailed(version, update_error(&e, tr(cx))),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn update_row(&self, t: Theme, tr: &'static Strings, cx: &mut Context<Self>) -> AnyElement {
        let current = env!("CARGO_PKG_VERSION");
        let s = &self.update;
        let (note, warn): (SharedString, bool) = match s {
            UpdateState::Idle => (fill(tr.version, &[current]).into(), false),
            UpdateState::Checking => (tr.update_checking.into(), false),
            UpdateState::Latest => (fill(tr.update_latest, &[current]).into(), false),
            UpdateState::Available(v) => (fill(tr.update_available, &[v, current]).into(), false),
            UpdateState::Installing(v) => (fill(tr.update_installing, &[v]).into(), false),
            UpdateState::Installed(v) => (fill(tr.update_installed, &[v]).into(), false),
            UpdateState::CheckFailed(e) => (fill(tr.update_check_failed, &[e]).into(), true),
            UpdateState::InstallFailed(_, e) => (fill(tr.update_install_failed, &[e]).into(), true),
        };
        let controls = div().flex().gap_2();
        let check = |label| {
            button("update-check", label, true, t).on_click(cx.listener(|p, _, _, cx| {
                p.check_now(cx);
                cx.notify();
            }))
        };
        let controls = match s {
            UpdateState::Idle | UpdateState::Latest | UpdateState::CheckFailed(_) => controls.child(check(tr.update_check)),
            UpdateState::Checking | UpdateState::Installing(_) => controls.child(button("update-wait", tr.update_check, false, t)),
            UpdateState::Available(v) | UpdateState::InstallFailed(v, _) => {
                let page = update::page_url(v);
                let notes = button("update-notes", tr.update_notes, true, t)
                    .on_click(move |_, _, _| pixust_win::open_url(&page));
                // A portable copy is not replaced: its user downloads the zip.
                let act = if update::is_installed_copy() {
                    let v = v.clone();
                    button("update-install", tr.update_install, true, t)
                        .bg(t.accent)
                        .text_color(t.on_accent)
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.install_update(v.clone(), cx);
                            cx.notify();
                        }))
                } else {
                    let page = update::page_url(v);
                    button("update-download", tr.update_download, true, t)
                        .on_click(move |_, _, _| pixust_win::open_url(&page))
                };
                controls.child(notes).child(act)
            }
            UpdateState::Installed(_) => controls.child(
                button("update-restart", tr.update_restart, true, t)
                    .bg(t.accent)
                    .text_color(t.on_accent)
                    .on_click(cx.listener(|p, _, w, cx| {
                        let _ = p.ed.update(cx, |e, cx| e.restart(w, cx));
                    })),
            ),
        };
        row(tr.update_version, Some((note, warn)), controls, t)
    }

    fn save_folder_row(&self, t: Theme, tr: &'static Strings, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.save_folder.clone().unwrap_or_else(pixust_win::default_screenshot_dir);
        // Checked as drawn, so a drive that comes back is noticed.
        let missing = self.save_folder.as_ref().is_some_and(|d| !d.is_dir());
        let note: SharedString = if missing {
            fill(tr.save_folder_missing, &[&short_path(&shown)]).into()
        } else {
            short_path(&shown).into()
        };
        let reset = self.save_folder.is_some().then(|| {
            button("folder-reset", tr.reset, true, t).on_click(cx.listener(|p, _, _, cx| {
                p.set_save_folder(None);
                cx.notify();
            }))
        });
        let pick = button("folder-pick", tr.batch_choose, true, t)
            .on_click(cx.listener(|p, _, _, cx| p.ask_save_folder(cx)));
        row(tr.save_folder, Some((note, missing)), div().flex().gap_2().children(reset).child(pick), t)
    }

    fn hotkey_row(&self, t: Theme, tr: &'static Strings, cx: &mut Context<Self>) -> AnyElement {
        let label: SharedString =
            if self.recording { tr.hotkey_press.into() } else { self.hotkeys.custom.to_string().into() };
        let box_ = button("hotkey", label, true, t)
            .min_w(px(150.))
            .justify_center()
            .border_1()
            .border_color(if self.recording { t.accent } else { gpui::transparent_black() })
            .on_click(cx.listener(|p, _, _, cx| {
                p.recording = !p.recording;
                p.rejected = false;
                cx.notify();
            }));
        let reset = (self.hotkeys.custom != Hotkey::default()).then(|| {
            button("hotkey-reset", tr.reset, true, t).on_click(cx.listener(|p, _, _, cx| {
                p.recording = false;
                p.set_hotkeys(HotkeyOptions { custom: Hotkey::default(), ..p.hotkeys });
                cx.notify();
            }))
        });
        let note: SharedString = if self.rejected {
            tr.hotkey_rejected.into()
        } else if self.daemon.is_some_and(|d| !d.custom) {
            tr.hotkey_taken.into()
        } else {
            tr.hotkey_hint.into()
        };
        let warn = self.rejected || self.daemon.is_some_and(|d| !d.custom);
        row(tr.hotkey, Some((note, warn)), div().flex().gap_2().children(reset).child(box_), t)
    }
}

/// A long path with its middle left out (`C:\Users\…\Pictures\Pixust`):
/// the note wraps badly at backslashes.
fn short_path(p: &std::path::Path) -> String {
    const MAX: usize = 48;
    let full = p.display().to_string();
    if full.chars().count() <= MAX {
        return full;
    }
    let parts: Vec<&str> = full.split('\\').collect();
    // Keep the drive and the first folder, then as many of the last ones as fit.
    let head = parts.iter().take(2).copied().collect::<Vec<_>>().join("\\");
    let mut tail: Vec<&str> = Vec::new();
    for part in parts.iter().skip(2).rev() {
        let len = head.chars().count() + 2 + tail.iter().chain([part]).map(|s| s.chars().count() + 1).sum::<usize>();
        if len > MAX && !tail.is_empty() {
            break;
        }
        tail.insert(0, part);
    }
    if tail.len() + 2 >= parts.len() { full } else { format!("{head}\\…\\{}", tail.join("\\")) }
}

/// Change the editing options and store them.
fn edit_options(window: &mut Window, cx: &mut gpui::App, f: impl FnOnce(&mut EditOptions)) {
    ui::change_prefs(window, cx, |p| f(&mut p.edit));
}

// ---- widgets ---------------------------------------------------------------

pub fn button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, enabled: bool, t: Theme) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .h_8()
        .px_3()
        .flex()
        .flex_none()
        .items_center()
        .rounded_md()
        .bg(t.hover)
        .text_sm()
        .text_color(t.fg)
        .whitespace_nowrap()
        .when(enabled, |d| d.hover(move |s| s.bg(t.active)))
        .when(!enabled, |d| d.opacity(0.4))
        .child(label.into())
}

/// A group of titled rows.
pub fn section(title: &'static str, t: Theme, rows: Vec<AnyElement>) -> AnyElement {
    let n = rows.len();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().px_1().text_sm().text_color(t.muted).child(title))
        .child(
            div().rounded_lg().bg(t.card).border_1().border_color(t.border).children(rows.into_iter().enumerate().map(
                move |(i, r)| div().when(i + 1 < n, |d| d.border_b_1().border_color(t.border)).child(r),
            )),
        )
        .into_any_element()
}

/// Label and note on the left, the control on the right. `note.1`: a warning.
pub fn row(label: &'static str, note: Option<(SharedString, bool)>, control: impl IntoElement, t: Theme) -> AnyElement {
    div()
        .px_4()
        .py_3()
        .min_h(px(56.))
        .flex()
        .items_center()
        .gap_4()
        .child(
            div().flex_1().min_w_0().flex().flex_col().gap_0p5().child(div().text_sm().child(label)).when_some(
                note,
                |d, (text, warn)| d.child(div().text_xs().text_color(if warn { t.warning } else { t.muted }).child(text)),
            ),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

pub fn toggle(id: &'static str, on: bool, t: Theme) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .w(px(40.))
        .h(px(22.))
        .p(px(3.))
        .flex()
        .items_center()
        .rounded_full()
        .bg(if on { t.accent } else { t.active })
        .when(on, |d| d.justify_end())
        .child(div().size_4().rounded_full().bg(gpui::white()).shadow_sm())
}

/// An open or closed [`dropdown`].
struct DropdownState {
    /// The option the keyboard is on while the list is open.
    open: Option<usize>,
    focus: FocusHandle,
}

const OPTION_HEIGHT: f32 = 32.0;
const LIST_PADDING: f32 = 4.0;

/// One choice out of a few, as in Windows' settings: a box with the current
/// one; its list opens over the box, the current option on top of it.
pub fn dropdown<V: Copy + PartialEq + 'static>(
    id: &'static str,
    options: impl IntoIterator<Item = (V, SharedString)>,
    current: V,
    t: Theme,
    window: &mut Window,
    cx: &mut gpui::App,
    pick: impl Fn(V, &mut Window, &mut gpui::App) + Clone + 'static,
) -> AnyElement {
    let options: Vec<(V, SharedString)> = options.into_iter().collect();
    let selected = options.iter().position(|(v, _)| *v == current).unwrap_or(0);
    let state = window.use_keyed_state(id, cx, |_, cx| DropdownState { open: None, focus: cx.focus_handle() });
    let (open, focus) = {
        let s = state.read(cx);
        (s.open, s.focus.clone())
    };
    let set_open = {
        let state = state.clone();
        move |open: Option<usize>, cx: &mut gpui::App| {
            state.update(cx, |s, cx| {
                s.open = open;
                cx.notify();
            })
        }
    };
    let label = options.get(selected).map(|(_, l)| l.clone()).unwrap_or_default();

    let box_ = button(id, label, true, t).w(px(180.)).justify_between().border_1().border_color(t.border).child(
        svg().path(icon("chevron-down")).size_3().flex_none().text_color(t.muted),
    );
    let box_ = box_.on_click({
        let (set_open, focus) = (set_open.clone(), focus.clone());
        move |_, window, cx| {
            window.focus(&focus, cx);
            set_open(Some(selected), cx);
        }
    });

    let list = open.map(|at| {
        let values: Vec<V> = options.iter().map(|(v, _)| *v).collect();
        let rows = options.into_iter().enumerate().map(|(i, (v, label))| {
            let (set_open, pick) = (set_open.clone(), pick.clone());
            div()
                .id((id, i))
                .relative()
                .h(px(OPTION_HEIGHT))
                .px_2()
                .flex()
                .items_center()
                .rounded_sm()
                .text_sm()
                .text_color(t.fg)
                .whitespace_nowrap()
                .when(i == at, |d| d.bg(t.hover))
                .hover(move |s| s.bg(t.active))
                .when(i == selected, |d| {
                    d.child(div().absolute().left_0().top_2().w(px(3.)).h_4().rounded_full().bg(t.accent))
                })
                .child(label)
                .on_click(move |_, window, cx| {
                    set_open(None, cx);
                    pick(v, window, cx);
                })
        }).collect::<Vec<_>>();
        let last = values.len().saturating_sub(1);
        let keys = {
            let set_open = set_open.clone();
            move |ev: &KeyDownEvent, window: &mut Window, cx: &mut gpui::App| {
                // Alt+F4 and the like are not for the list.
                let m = ev.keystroke.modifiers;
                if m.alt || m.control || m.platform {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "escape" | "tab" => set_open(None, cx),
                    "up" => set_open(Some(at.saturating_sub(1)), cx),
                    "down" => set_open(Some((at + 1).min(last)), cx),
                    "home" => set_open(Some(0), cx),
                    "end" => set_open(Some(last), cx),
                    "enter" | "space" => {
                        set_open(None, cx);
                        if let Some(v) = values.get(at) {
                            pick(*v, window, cx);
                        }
                    }
                    _ => return,
                }
                // Esc would close the page.
                cx.stop_propagation();
            }
        };
        let viewport = window.viewport_size();
        let dismiss = move |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut gpui::App| set_open(None, cx);
        let list = div()
            .absolute()
            .top_0()
            .left_0()
            // Covers the window: a click beside the list only closes it, and
            // the page does not scroll away under it.
            .child(
                deferred(
                    anchored().position(point(px(0.), px(0.))).child(
                        div()
                            .w(viewport.width)
                            .h(viewport.height)
                            .occlude()
                            .on_mouse_down(MouseButton::Left, dismiss.clone())
                            .on_mouse_down(MouseButton::Right, dismiss),
                    ),
                )
                .priority(1),
            )
            .child(
                deferred(
                    anchored()
                        .offset(point(px(0.), px(-(LIST_PADDING + 1.0 + selected as f32 * OPTION_HEIGHT))))
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .w(px(180.))
                                .p(px(LIST_PADDING))
                                .flex()
                                .flex_col()
                                .rounded_lg()
                                .bg(t.panel)
                                .border_1()
                                .border_color(t.border)
                                .font_family(ui::font(cx))
                                .occlude()
                                .children(rows),
                        ),
                )
                .priority(2),
            );
        (list, keys)
    });
    // Focusable when closed too: keys must still reach the page. The handler
    // belongs on the focused element, as only it and its parents get keys.
    div()
        .relative()
        .track_focus(&focus)
        .child(box_)
        .when_some(list, |d, (list, keys)| d.on_key_down(keys).child(list))
        .into_any_element()
}

/// One choice out of a few, side by side.
pub fn segmented<V: Copy + PartialEq + 'static>(
    id: &'static str,
    options: impl IntoIterator<Item = (V, SharedString)>,
    current: V,
    t: Theme,
    pick: impl Fn(V, &mut Window, &mut gpui::App) + Clone + 'static,
) -> AnyElement {
    div()
        .flex()
        .p(px(2.))
        .gap_0p5()
        .rounded_md()
        .bg(t.hover)
        .children(options.into_iter().enumerate().map(|(i, (v, label))| {
            let pick = pick.clone();
            div()
                .id((id, i))
                .h_7()
                .px_3()
                .flex()
                .items_center()
                .rounded_sm()
                .text_sm()
                .whitespace_nowrap()
                .when(v == current, |d| d.bg(t.panel).text_color(t.fg).shadow_sm())
                .when(v != current, |d| d.text_color(t.muted).hover(move |s| s.text_color(t.fg)))
                .child(label)
                .on_click(move |_, window, cx| pick(v, window, cx))
        }))
        .into_any_element()
}

/// A quality from 10 to 100 in steps of 5.
fn quality(
    id: &'static str,
    value: u8,
    t: Theme,
    set: impl Fn(&mut EditOptions, u8) + Copy + 'static,
) -> AnyElement {
    let step = |n: usize, label: &'static str, to: u8| {
        div()
            .id((id, n))
            .size_7()
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .when(to != value, |d| d.hover(move |s| s.bg(t.active)))
            .when(to == value, |d| d.opacity(0.35))
            .child(label)
            .on_click(move |_, window, cx| edit_options(window, cx, |o| set(o, to)))
    };
    div()
        .flex()
        .items_center()
        .p(px(2.))
        .rounded_md()
        .bg(t.hover)
        .text_sm()
        .child(step(0, "−", value.saturating_sub(5).max(10)))
        .child(div().w(px(44.)).flex().justify_center().child(value.to_string()))
        .child(step(1, "+", (value + 5).min(100)))
        .into_any_element()
}

/// The bar at the top of a page, with the way back to the editor.
pub fn page_header(
    title: &'static str,
    tr: &'static Strings,
    t: Theme,
    back: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .h(px(ui::TOOLBAR_HEIGHT))
        .flex_none()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(t.border)
        .child(ui::icon_button("page-back", "back", tr.back, false, true, t).on_click(back))
        .child(div().text_sm().child(title))
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = ui::theme(window, cx);
        let p = prefs(cx);
        let o = p.edit;
        let tr = tr(cx);
        let text = |s: &'static str| Some((SharedString::from(s), false));
        let warn = |s: &'static str| Some((SharedString::from(s), true));

        let appearance = section(
            tr.appearance,
            t,
            vec![
                row(
                    tr.theme_label,
                    None,
                    dropdown(
                        "theme",
                        ThemeMode::ALL.map(|m| (m, tr.theme(m).into())),
                        p.theme,
                        t,
                        window,
                        cx,
                        |m, w, cx| ui::change_prefs(w, cx, |p| p.theme = m),
                    ),
                    t,
                ),
                row(
                    tr.language,
                    None,
                    dropdown(
                        "lang",
                        Lang::ALL.map(|l| (l, l.native_name().into())),
                        p.lang,
                        t,
                        window,
                        cx,
                        |l, w, cx| ui::change_prefs(w, cx, |p| p.lang = l),
                    ),
                    t,
                ),
            ],
        );

        let mut capture = Vec::new();
        if self.daemon.is_none() {
            let start = button("daemon-start", tr.start, true, t).on_click(cx.listener(|p, _, _, cx| {
                p.start_daemon(cx);
                cx.notify();
            }));
            capture.push(row(tr.daemon_stopped, warn(tr.daemon_stopped_note), start, t));
        }
        let use_prtsc = self.hotkeys.print_screen;
        // Windows 11 can hand the key to its own tool even after we got it.
        let snipping = use_prtsc && settings::system_prtsc_snipping();
        let prtsc_note = if snipping {
            warn(tr.prtsc_snipping)
        } else if use_prtsc && self.daemon.is_some_and(|d| !d.print_screen) {
            warn(tr.hotkey_taken)
        } else {
            None
        };
        let prtsc = div()
            .flex()
            .items_center()
            .gap_3()
            .when(snipping, |d| {
                d.child(button("prtsc-settings", tr.windows_settings, true, t).on_click(|_, _, _| {
                    pixust_win::shell_open(pixust_win::KEYBOARD_SETTINGS);
                }))
            })
            .child(toggle("prtsc", use_prtsc, t).on_click(cx.listener(|p, _, _, cx| {
                p.set_hotkeys(HotkeyOptions { print_screen: !p.hotkeys.print_screen, ..p.hotkeys });
                cx.notify();
            })));
        capture.push(row(tr.prtsc, prtsc_note, prtsc, t));
        capture.push(self.hotkey_row(t, tr, cx));
        capture.push(self.save_folder_row(t, tr, cx));
        capture.push(row(
            tr.autostart,
            text(tr.autostart_note),
            toggle("autostart", self.autostart, t).on_click(cx.listener(|p, _, _, cx| {
                p.toggle_autostart(cx);
                cx.notify();
            })),
            t,
        ));

        let editing = section(
            tr.editing,
            t,
            vec![
                row(
                    tr.recognize,
                    text(tr.recognize_note),
                    toggle("recognize", o.recognize_shapes, t)
                        .on_click(|_, w, cx| edit_options(w, cx, |o| o.recognize_shapes = !o.recognize_shapes)),
                    t,
                ),
                row(
                    tr.confirm_overwrite,
                    text(tr.confirm_overwrite_note),
                    toggle("confirm", o.confirm_overwrite, t)
                        .on_click(|_, w, cx| edit_options(w, cx, |o| o.confirm_overwrite = !o.confirm_overwrite)),
                    t,
                ),
            ],
        );

        let mut saving = vec![
            row(tr.jpeg_quality, None, quality("jpeg", o.jpeg_quality, t, |o, q| o.jpeg_quality = q), t),
            row(
                tr.webp_mode,
                None,
                dropdown(
                    "webp",
                    [(false, tr.lossless.into()), (true, tr.lossy.into())],
                    o.webp_lossy,
                    t,
                    window,
                    cx,
                    |v, w, cx| edit_options(w, cx, |o| o.webp_lossy = v),
                ),
                t,
            ),
        ];
        if o.webp_lossy {
            saving.push(row(tr.webp_quality, None, quality("webpq", o.webp_quality, t, |o, q| o.webp_quality = q), t));
        }

        let registered = self.registered;
        let files = section(
            tr.files,
            t,
            vec![
                row(
                    tr.open_with,
                    text(tr.open_with_note),
                    toggle("assoc", registered, t).on_click(cx.listener(|p, _, _, cx| {
                        p.toggle_registered();
                        cx.notify();
                    })),
                    t,
                ),
                row(
                    tr.default_app,
                    text(tr.default_app_note),
                    button("default-app", tr.windows_settings, registered, t)
                        .when(registered, |d| d.on_click(|_, _, _| assoc::open_default_apps())),
                    t,
                ),
            ],
        );

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .child(page_header(tr.settings, tr, t, cx.listener(|p, _, w, cx| p.close(w, cx))))
            .child(
                div().id("settings-scroll").flex_1().min_h_0().overflow_y_scroll().child(
                    div()
                        .w_full()
                        .max_w(px(760.))
                        .mx_auto()
                        .p_6()
                        .flex()
                        .flex_col()
                        .gap_6()
                        .when_some(self.error.clone(), |d, e| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_sm()
                                    .text_color(t.warning)
                                    .child(svg().path(icon("close")).size_4().text_color(t.warning))
                                    .child(e),
                            )
                        })
                        .child(appearance)
                        .child(section(tr.capture_section, t, capture))
                        .child(editing)
                        .child(section(tr.saving, t, saving))
                        .child(files)
                        .child(section(
                            tr.updates,
                            t,
                            vec![
                                self.update_row(t, tr, cx),
                                row(
                                    tr.check_updates,
                                    text(tr.check_updates_note),
                                    toggle("check-updates", self.check_updates, t).on_click(cx.listener(|p, _, _, cx| {
                                        p.check_updates = !p.check_updates;
                                        settings::set_check_updates(p.check_updates);
                                        cx.notify();
                                    })),
                                    t,
                                ),
                            ],
                        )),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::short_path;
    use std::path::Path;

    #[test]
    fn long_paths_lose_their_middle() {
        assert_eq!(short_path(Path::new(r"C:\Users\me\Pictures\Pixust")), r"C:\Users\me\Pictures\Pixust");
        assert_eq!(
            short_path(Path::new(r"C:\Users\someone\Documents\Projects\2026\Screenshots\Team shots\december")),
            r"C:\Users\…\2026\Screenshots\Team shots\december"
        );
        let one = format!(r"D:\{}", "x".repeat(80));
        assert_eq!(short_path(Path::new(&one)), one, "nothing to leave out");
    }
}

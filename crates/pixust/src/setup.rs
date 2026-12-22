//! The installer's window, in Pixust's own look: `pixust --setup`.
//!
//! `pixust-setup` unpacks this program and the daemon into a temporary
//! folder and runs it from there; it installs the two of them, and ends with
//! an exit code from [`setup_exit`]. Should it not start (no usable graphics,
//! say), `pixust-setup` falls back on the system's dialog.

use std::sync::atomic::{AtomicI32, Ordering};

use gpui::{
    Context, FocusHandle, Hsla, KeyDownEvent, SharedString, Stateful, Window, div, img, prelude::*, px,
};
use pixust_win::{
    install::{self, Layout, SetupText, setup_exit},
    settings,
};

use crate::{
    i18n::{fill, prefs},
    settings_page::{button, toggle},
    title_bar::{mark, title_bar},
    ui::{Theme, font, theme},
};

fn sha(data: &[u8]) -> Result<String, String> {
    pixust_win::update::sha256_hex(data).map_err(|e| format!("{e:?}"))
}

static EXIT: AtomicI32 = AtomicI32::new(setup_exit::CANCELLED);

/// The exit code for how the installation went.
pub fn exit_code() -> i32 {
    EXIT.load(Ordering::Relaxed)
}

enum Stage {
    Ask,
    Installing,
    Done,
    Failed(SharedString),
}

pub struct SetupView {
    layout: Layout,
    update: bool,
    autostart: bool,
    /// SHA-256 of the program and the daemon to install.
    expect: Option<String>,
    stage: Stage,
    pub focus: FocusHandle,
}

impl SetupView {
    pub fn new(layout: Layout, autostart: bool, expect: Option<String>, cx: &mut Context<Self>) -> Self {
        let update = layout.is_installed();
        Self {
            // An update keeps the choice made before; a first install suggests it.
            autostart: autostart || settings::autostart_enabled() || !update,
            update,
            expect,
            layout,
            stage: Stage::Ask,
            focus: cx.focus_handle(),
        }
    }

    pub fn is_installing(&self) -> bool {
        matches!(self.stage, Stage::Installing)
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.stage, Stage::Ask) {
            return;
        }
        self.stage = Stage::Installing;
        let (layout, autostart, expect) = (self.layout.clone(), self.autostart, self.expect.clone());
        let changed = install::setup_text(pixust_win::settings::lang()).changed;
        let work = cx.background_spawn(async move {
            // This program, and the daemon unpacked beside it.
            let here = std::env::current_exe().map_err(|e| e.to_string())?;
            let editor = std::fs::read(&here).map_err(|e| e.to_string())?;
            let daemon = here.with_file_name(install::DAEMON);
            let daemon = std::fs::read(&daemon).map_err(|e| format!("{}: {e}", daemon.display()))?;
            let sums = format!("{},{}", sha(&editor)?, sha(&daemon)?);
            if expect.as_deref() != Some(sums.as_str()) {
                return Err(changed.to_string());
            }
            install::install_and_start(&layout, &editor, &daemon, env!("CARGO_PKG_VERSION"), autostart)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |v, cx| {
                v.stage = match result {
                    Ok(()) => {
                        EXIT.store(setup_exit::INSTALLED, Ordering::Relaxed);
                        Stage::Done
                    }
                    Err(e) => {
                        EXIT.store(setup_exit::FAILED, Ordering::Relaxed);
                        Stage::Failed(e.into())
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn open_pixust(&mut self, window: &mut Window) {
        let _ = std::process::Command::new(self.layout.dir.join(install::EDITOR)).spawn();
        window.remove_window();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match (ev.keystroke.key.as_str(), &self.stage) {
            ("enter", Stage::Ask) => self.install(cx),
            ("enter", Stage::Done) => self.open_pixust(window),
            ("escape", Stage::Installing) => {}
            ("escape", _) => window.remove_window(),
            _ => return,
        }
        cx.notify();
    }
}

/// The button that does what the page is for.
fn primary(id: &'static str, label: &'static str, t: Theme) -> Stateful<gpui::Div> {
    let hover = t.accent.opacity(0.88);
    button(id, label, true, t).bg(t.accent).text_color(t.on_accent).hover(move |s| s.bg(hover)).px_4()
}

impl Render for SetupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(window, cx);
        let s: SetupText = install::setup_text(prefs(cx).lang);
        let version = env!("CARGO_PKG_VERSION");
        let text = |s: SharedString, color: Hsla| div().text_sm().text_color(color).child(s);

        let (heading, body): (SharedString, Vec<gpui::AnyElement>) = match &self.stage {
            Stage::Ask | Stage::Installing => {
                let heading = fill(if self.update { s.ask_update } else { s.ask }, &[version]);
                let folder = fill(s.folder, &[&self.layout.dir.display().to_string()]);
                let on = self.autostart;
                let enabled = matches!(self.stage, Stage::Ask);
                let check = div()
                    .id("autostart")
                    .mt_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(toggle("autostart-toggle", on, t))
                    .child(s.autostart)
                    .when(!enabled, |d| d.opacity(0.5))
                    .when(enabled, |d| {
                        d.on_click(cx.listener(|v, _, _, cx| {
                            v.autostart = !v.autostart;
                            cx.notify();
                        }))
                    });
                let body = vec![
                    text(s.note.into(), t.muted).into_any_element(),
                    text(folder.into(), t.muted).into_any_element(),
                    check.into_any_element(),
                ];
                (heading.into(), body)
            }
            Stage::Done => (s.done.into(), vec![text(s.done_detail.into(), t.muted).into_any_element()]),
            Stage::Failed(e) => (s.failed.into(), vec![text(e.clone(), t.warning).into_any_element()]),
        };

        let buttons = match self.stage {
            Stage::Ask => div()
                .child(button("cancel", s.cancel, true, t).on_click(|_, w, _| w.remove_window()))
                .child(
                    primary("install", if self.update { s.update } else { s.install }, t)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.install(cx);
                            cx.notify();
                        })),
                ),
            Stage::Installing => div().child(text(s.installing.into(), t.muted)),
            Stage::Done => div()
                .child(button("close", s.close, true, t).on_click(|_, w, _| w.remove_window()))
                .child(primary("open", s.open, t).on_click(cx.listener(|v, _, w, _| v.open_pixust(w)))),
            Stage::Failed(_) => div().child(button("close", s.close, true, t).on_click(|_, w, _| w.remove_window())),
        };

        const MARK: f32 = 56.0;
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .font_family(font(cx))
            .text_color(t.fg)
            .child(title_bar(s.title.into(), t, window, cx, false))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_8()
                    .pt_4()
                    .pb_6()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap_5()
                            .children(
                                mark((MARK * window.scale_factor()).round() as u32)
                                    .map(|m| img(m).size(px(MARK)).flex_none()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(div().text_xl().child(heading))
                                    .children(body),
                            ),
                    )
                    .child(div().flex_1())
                    .child(buttons.flex().items_center().justify_end().gap_2()),
            )
    }
}

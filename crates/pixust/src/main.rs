//! Pixust editor: image viewer, crop and annotation, save and convert.
//!
//! Usage: `pixust [IMAGE]`, `pixust --open` to start with the open dialog, or
//! `pixust --settings` to start on the settings page. `pixust --setup
//! [--autostart]` is the installer's window (see `setup`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod batch;
mod canvas;
mod crop;
mod editor;
mod i18n;
mod open;
mod perf;
mod prompt;
mod settings_page;
mod setup;
mod title_bar;
mod tools;
mod ui;
mod vector;

use std::path::PathBuf;

use gpui::{App, Bounds, KeyBinding, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

use crate::editor::Editor;

pub mod actions {
    gpui::actions!(
        pixust,
        [
            Open, Capture, Save, SaveAs, Copy, Paste, RemoveAnnotation, Settings, Undo, Redo, FitView, ActualSize, ZoomIn, ZoomOut, Prev, Next, First, Last,
            HandTool, PencilTool, HighlighterTool, ShapeTool, CropTool, RotateCw, RotateCcw, FlipH, Cancel,
            Confirm,
        ]
    );
}

use actions::*;

fn main() {
    let mut path: Option<PathBuf> = None;
    let mut open_dialog = false;
    let mut settings = false;
    let mut first_frame_exit = false;
    let mut setup = false;
    let mut autostart = false;
    let mut expect: Option<String> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--open") => open_dialog = true,
            Some("--settings") => settings = true,
            Some("--first-frame-exit") => first_frame_exit = true,
            Some("--setup") => setup = true,
            Some("--autostart") => autostart = true,
            Some("--expect") => expect = args.next().and_then(|a| a.into_string().ok()),
            // Absolute: its folder is listed for previous and next.
            _ => path = Some(std::path::absolute(&arg).unwrap_or_else(|_| PathBuf::from(&arg))),
        }
    }

    if setup {
        return run_setup(autostart, expect);
    }

    application().with_assets(assets::Assets).run(move |cx: &mut App| {
        cx.set_global(i18n::Prefs::load());
        let ctx = Some("Editor");
        cx.bind_keys([
            KeyBinding::new("ctrl-o", Open, ctx),
            KeyBinding::new("ctrl-n", Capture, ctx),
            KeyBinding::new("ctrl-s", Save, ctx),
            KeyBinding::new("ctrl-shift-s", SaveAs, ctx),
            KeyBinding::new("ctrl-v", Paste, ctx),
            KeyBinding::new("backspace", RemoveAnnotation, ctx),
            KeyBinding::new("ctrl-,", Settings, ctx),
            KeyBinding::new("ctrl-c", Copy, ctx),
            KeyBinding::new("ctrl-z", Undo, ctx),
            KeyBinding::new("ctrl-y", Redo, ctx),
            KeyBinding::new("ctrl-shift-z", Redo, ctx),
            KeyBinding::new("ctrl-0", FitView, ctx),
            KeyBinding::new("ctrl-1", ActualSize, ctx),
            KeyBinding::new("ctrl-=", ZoomIn, ctx),
            KeyBinding::new("ctrl-+", ZoomIn, ctx),
            KeyBinding::new("ctrl--", ZoomOut, ctx),
            KeyBinding::new("left", Prev, ctx),
            KeyBinding::new("right", Next, ctx),
            KeyBinding::new("home", First, ctx),
            KeyBinding::new("end", Last, ctx),
            KeyBinding::new("v", HandTool, ctx),
            KeyBinding::new("p", PencilTool, ctx),
            KeyBinding::new("h", HighlighterTool, ctx),
            KeyBinding::new("s", ShapeTool, ctx),
            KeyBinding::new("c", CropTool, ctx),
            KeyBinding::new("r", RotateCw, ctx),
            KeyBinding::new("shift-r", RotateCcw, ctx),
            KeyBinding::new("f", FlipH, ctx),
            KeyBinding::new("escape", Cancel, ctx),
            KeyBinding::new("enter", Confirm, ctx),
        ]);
        // Questions in Pixust's own look, not the system's task dialog.
        cx.set_prompt_builder(prompt::build);

        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        let path = path.clone();
        // Where the last window closed, if that is still on a screen.
        let placement = pixust_win::settings::window_placement().filter(|p| pixust_win::window::placement_fits(p));
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("Pixust".into()), appears_transparent: true, ..Default::default() }),
                window_background: WindowBackgroundAppearance::MicaBackdrop,
                window_min_size: Some(size(px(640.), px(400.))),
                focus: true,
                // Else shown below, where the last window closed: not first in the middle.
                show: placement.is_none(),
                ..Default::default()
            },
            move |window, cx| {
                if let (Some(p), Some(h)) = (placement.clone(), ui::hwnd(window)) {
                    // Once GPUI is done building it: the moves and resizes this
                    // causes must reach the window. (Never `activate_window` after
                    // this: it would move the window back to the middle.)
                    cx.foreground_executor()
                        .spawn(async move {
                            if !pixust_win::window::restore_placement(h, &p) {
                                pixust_win::window::show_and_focus(h);
                            }
                        })
                        .detach();
                }
                let editor = cx.new(|cx| {
                    let mut e = Editor::new(cx);
                    e.first_frame_exit = first_frame_exit;
                    e
                });
                ui::attach(&editor, cx);
                ui::watch_appearance(&editor, window, cx);
                ui::watch_activation(&editor, window, cx);
                // Our theme may differ from the system's: set the window frame now
                // and again once GPUI has set its own.
                ui::apply_title_bar(window, cx);
                window.on_next_frame(|w, cx| ui::apply_title_bar(w, cx));
                editor.update(cx, |e, cx| {
                    if let Some(p) = &path {
                        e.load(p, window, cx);
                    } else if open_dialog {
                        e.open_dialog(window, cx);
                    }
                });
                let handle = editor.clone();
                window.on_window_should_close(cx, move |window, cx| handle.update(cx, |e, cx| e.should_close(window, cx)));
                window.focus(&editor.read(cx).focus.clone(), cx);
                if settings {
                    editor.update(cx, |e, cx| e.open_settings(window, cx));
                }
                editor
            },
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}

/// The installer's window; the process ends with its exit code.
/// `expect`: SHA-256 of this program and of the daemon beside it, as
/// `pixust-setup` unpacked them.
fn run_setup(autostart: bool, expect: Option<String>) {
    let Some(layout) = pixust_win::install::Layout::current_user() else {
        std::process::exit(pixust_win::install::setup_exit::FAILED);
    };
    application().with_assets(assets::Assets).run(move |cx: &mut App| {
        cx.set_global(i18n::Prefs::load());
        let bounds = Bounds::centered(None, size(px(560.), px(330.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(pixust_win::install::setup_text(pixust_win::settings::lang()).title.into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_background: WindowBackgroundAppearance::MicaBackdrop,
                is_resizable: false,
                focus: true,
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| setup::SetupView::new(layout.clone(), autostart, expect.clone(), cx));
                ui::apply_title_bar(window, cx);
                window.on_next_frame(|w, cx| ui::apply_title_bar(w, cx));
                // Follow the system's light or dark colours while open.
                view.update(cx, |_, cx| cx.observe_window_appearance(window, |_, w, _| w.refresh()).detach());
                // Not while it is halfway through.
                let v = view.clone();
                window.on_window_should_close(cx, move |_, cx| !v.read(cx).is_installing());
                window.focus(&view.read(cx).focus.clone(), cx);
                view
            },
        );
        // No window (GPUI may start without graphics): an exit code the
        // installer does not know, so that it asks with its own dialog.
        cx.foreground_executor()
            .spawn(async move {
                if window.await.is_err() {
                    std::process::exit(3);
                }
            })
            .detach();
        cx.on_window_closed(|_, _| std::process::exit(setup::exit_code())).detach();
        cx.activate(true);
    });
    std::process::exit(setup::exit_code());
}

//! The batch conversion page: many files to one format.

use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use gpui::{
    Context, ExternalPaths, FocusHandle, KeyDownEvent, PathPromptOptions, SharedString, WeakEntity, Window, div,
    prelude::*, px, svg, uniform_list,
};
use pixust_core::files::{self, SaveOptions};

use crate::{
    assets::icon,
    editor::Editor,
    i18n::{Strings, fill, prefs, tr},
    open,
    settings_page::{button, page_header, row, section, segmented},
    ui,
};

#[derive(Clone)]
enum State {
    Waiting,
    Working,
    Done,
    Failed(SharedString),
}

struct Item {
    path: PathBuf,
    state: State,
}

pub struct BatchPage {
    ed: WeakEntity<Editor>,
    pub focus: FocusHandle,
    items: Vec<Item>,
    ext: &'static str,
    /// `None`: next to each original.
    out: Option<PathBuf>,
    /// Workers still running.
    workers: usize,
    stopping: bool,
}

/// `dir/stem.ext`, or `stem_2.ext` and so on: created empty, so that two
/// files converting at once cannot pick the same name.
fn reserve(dir: &Path, stem: &str, ext: &str) -> io::Result<PathBuf> {
    for n in 1.. {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}_{n}.{ext}") };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// Convert one file. Never overwrites anything.
fn convert(
    path: &Path,
    out: Option<&Path>,
    ext: &str,
    opts: &SaveOptions,
    tr: &'static Strings,
) -> Result<PathBuf, String> {
    let o = open::open(path, tr)?;
    let dir = out.or(path.parent()).ok_or("no folder")?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let text = |e: io::Error| e.to_string();
    let data = files::encode(&o.image, ext, opts, &o.meta).map_err(text)?;
    let target = reserve(dir, &stem, ext).map_err(text)?;
    fs::write(&target, data).map_err(|e| {
        let _ = fs::remove_file(&target);
        text(e)
    })?;
    Ok(target)
}

impl BatchPage {
    pub fn new(ed: WeakEntity<Editor>, files: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut p = Self {
            ed,
            focus: cx.focus_handle(),
            items: Vec::new(),
            ext: "png",
            out: None,
            workers: 0,
            stopping: false,
        };
        p.add(files);
        p
    }

    /// Add images, and the images directly inside folders.
    fn add(&mut self, paths: Vec<PathBuf>) {
        let mut known: HashSet<PathBuf> = self.items.iter().map(|i| i.path.clone()).collect();
        for p in paths {
            let found = if p.is_dir() {
                // `siblings` lists the folder of a file, whether or not that exists.
                files::siblings(&p.join("_"))
            } else if files::is_image(&p) {
                vec![p]
            } else {
                vec![]
            };
            for path in found {
                if known.insert(path.clone()) {
                    self.items.push(Item { path, state: State::Waiting });
                }
            }
        }
    }

    pub fn running(&self) -> bool {
        self.workers > 0
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stopping = true;
        let _ = self.ed.update(cx, |e, cx| e.close_page(window, cx));
    }

    fn ask_files(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rx: gpui::Task<Vec<PathBuf>> = if folder {
            let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: None });
            cx.background_spawn(async move { rx.await.ok().and_then(Result::ok).flatten().unwrap_or_default() })
        } else {
            crate::open::ask_images(window, cx, tr(cx).batch_add_title, true)
        };
        cx.spawn(async move |this, cx| {
            let paths = rx.await;
            if !paths.is_empty() {
                let _ = this.update(cx, |p, cx| {
                    p.add(paths);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn ask_out(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await {
                let _ = this.update(cx, |p, cx| {
                    p.out = paths.pop();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.running() {
            return;
        }
        self.stopping = false;
        for i in &mut self.items {
            i.state = State::Waiting;
        }
        // Each worker holds a decoded image or two: a few are enough.
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        self.workers = (cores / 2).clamp(1, 4).min(self.items.len());
        let (ext, out) = (self.ext, self.out.clone());
        let (opts, tr) = (open::save_options(&prefs(cx).edit), tr(cx));
        for _ in 0..self.workers {
            let out = out.clone();
            cx.spawn(async move |this, cx| {
                loop {
                    let next = this.update(cx, |p, cx| {
                        let i = p.items.iter().position(|i| matches!(i.state, State::Waiting)).filter(|_| !p.stopping);
                        match i {
                            Some(i) => p.items[i].state = State::Working,
                            None => p.workers -= 1,
                        }
                        cx.notify();
                        i.map(|i| (i, p.items[i].path.clone()))
                    });
                    let Ok(Some((i, path))) = next else { return };
                    let out = out.clone();
                    let done = cx
                        .background_executor()
                        .spawn(async move { convert(&path, out.as_deref(), ext, &opts, tr) })
                        .await;
                    let _ = this.update(cx, |p, cx| {
                        p.items[i].state = match done {
                            Ok(_) => State::Done,
                            Err(e) => State::Failed(e.into()),
                        };
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }
}

impl Render for BatchPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = ui::theme(window, cx);
        let tr = tr(cx);
        let edit = prefs(cx).edit;
        let running = self.running();
        let total = self.items.len();
        let done = self.items.iter().filter(|i| matches!(i.state, State::Done)).count();
        let failed = self.items.iter().filter(|i| matches!(i.state, State::Failed(_))).count();

        let this = cx.weak_entity();
        let format = segmented(
            "batch-format",
            files::SAVE_EXTS.iter().map(|&e| (e, SharedString::from(tr.format_name(e)))),
            self.ext,
            t,
            move |ext, _, cx| {
                let _ = this.update(cx, |p, cx| {
                    if !p.running() {
                        p.ext = ext;
                        cx.notify();
                    }
                });
            },
        );
        let out_note = match &self.out {
            Some(p) => p.display().to_string().into(),
            None => SharedString::from(tr.batch_same_folder),
        };
        let out = div()
            .flex()
            .gap_2()
            .when(self.out.is_some() && !running, |d| {
                d.child(button("out-same", tr.reset, true, t).on_click(cx.listener(|p, _, _, cx| {
                    p.out = None;
                    cx.notify();
                })))
            })
            .child(
                button("out-pick", tr.batch_choose, !running, t)
                    .when(!running, |d| d.on_click(cx.listener(|p, _, _, cx| p.ask_out(cx)))),
            );
        let options = section(
            tr.batch_convert_to,
            t,
            vec![
                row(tr.batch_format, Some((ui::format_label(self.ext, &edit, tr).into(), false)), format, t),
                row(tr.batch_out, Some((out_note, false)), out, t),
            ],
        );

        let add_button = |id, label, folder| {
            button(id, label, !running, t)
                .when(!running, |d| d.on_click(cx.listener(move |p, _, w, cx| p.ask_files(folder, w, cx))))
        };
        let progress = if total == 0 {
            tr.batch_empty.to_string()
        } else if failed > 0 {
            fill(tr.batch_progress_failed, &[&done.to_string(), &total.to_string(), &failed.to_string()])
        } else {
            fill(tr.batch_progress, &[&done.to_string(), &total.to_string()])
        };
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .child(add_button("add-files", tr.batch_add, false))
            .child(add_button("add-folder", tr.batch_add_folder, true))
            .when(total > 0 && !running, |d| {
                d.child(button("clear", tr.batch_clear, true, t).on_click(cx.listener(|p, _, _, cx| {
                    p.items.clear();
                    cx.notify();
                })))
            })
            .child(div().flex_1().px_2().text_sm().text_color(t.muted).child(progress));
        bar = if running {
            bar.child(button("stop", tr.batch_stop, !self.stopping, t).on_click(cx.listener(|p, _, _, cx| {
                p.stopping = true;
                cx.notify();
            })))
        } else {
            bar.child(
                button("start", tr.batch_start, total > 0, t)
                    .when(total > 0, |d| d.bg(t.accent).text_color(t.on_accent).hover(|s| s.opacity(0.9)))
                    .when(total > 0, |d| {
                        d.on_click(cx.listener(|p, _, _, cx| {
                            p.start(cx);
                            cx.notify();
                        }))
                    }),
            )
        };

        let list = uniform_list(
            "batch-list",
            total,
            cx.processor(move |p, range: std::ops::Range<usize>, _, _| {
                p.items[range]
                    .iter()
                    .map(|i| {
                        let name = i.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let (mark, color, note) = match &i.state {
                            State::Waiting => (None, t.muted, SharedString::default()),
                            State::Working => (None, t.muted, tr.batch_working.into()),
                            State::Done => (Some("check"), t.accent, SharedString::default()),
                            State::Failed(e) => (Some("close"), t.warning, e.clone()),
                        };
                        div()
                            .w_full()
                            .h_8()
                            .px_4()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_sm()
                            .child(
                                div()
                                    .size_4()
                                    .flex_none()
                                    .children(mark.map(|m| svg().path(icon(m)).size_4().text_color(color))),
                            )
                            .child(div().flex_none().max_w(px(420.)).truncate().child(name))
                            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(color).child(note))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|p, ev: &KeyDownEvent, w, cx| {
                if ev.keystroke.key == "escape" && !p.running() {
                    p.close(w, cx);
                }
            }))
            .on_drop(cx.listener(|p, paths: &ExternalPaths, _, cx| {
                if !p.running() {
                    p.add(paths.paths().to_vec());
                    cx.notify();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .child(page_header(tr.batch, tr, t, cx.listener(|p, _, w, cx| p.close(w, cx))))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .max_w(px(860.))
                    .mx_auto()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(options)
                    .child(bar)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .rounded_lg()
                            .bg(t.card)
                            .border_1()
                            .border_color(t.border)
                            .overflow_hidden()
                            .child(list),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_without_overwriting() {
        let dir = std::env::temp_dir().join(format!("pixust-batch-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
        for n in ["a.png", "a.bmp"] {
            files::save(&img, &dir.join(n), &SaveOptions::default(), &Default::default()).unwrap();
        }
        fs::write(dir.join("broken.png"), b"not an image").unwrap();
        let tr = crate::i18n::strings(pixust_win::settings::Lang::En);
        let go = |n: &str| convert(&dir.join(n), None, "webp", &SaveOptions::default(), tr);
        assert_eq!(go("a.png").unwrap(), dir.join("a.webp"));
        assert_eq!(go("a.bmp").unwrap(), dir.join("a_2.webp"));
        assert!(go("broken.png").is_err());
        assert!(!dir.join("broken.webp").exists());
        assert_eq!(files::open(&dir.join("a_2.webp")).unwrap().image, img);
        fs::remove_dir_all(dir).unwrap();
    }
}

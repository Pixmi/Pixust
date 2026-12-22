//! Editor state, commands and input. Rendering of the chrome is in `ui.rs`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Context, ExternalPaths, FocusHandle, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    Entity, MouseUpEvent, Pixels, PromptButton, PromptLevel, RenderImage, ScrollDelta, ScrollEvent,
    SharedString, Task, Window, point, prelude::*, px, quad, rgb,
};
use image::RgbaImage;
use pixust_core::{
    Annotation, Document, Orient, Pt, RectI, Rgba, Shape, Stroke, Tool, View,
    files::{self, Animation, Metadata, Opened},
    hit, recognize, render,
};
use pixust_win::Pasted;

use crate::{
    actions::*,
    batch::BatchPage,
    canvas::{Pyramid, annotation_paths, polyline_path},
    crop,
    i18n::{fill, prefs, tr},
    open,
    settings_page::{SettingsPage, daemon_exe},
    tools::{ActiveTool, Menu, Styles},
    ui::{self, Chrome},
};

/// An image read and made ready off the UI thread.
struct Prepared {
    opened: Opened,
    /// The display pyramid's levels.
    mips: Vec<RgbaImage>,
    /// The file's time then: a read-ahead of a file changed since is not used.
    modified: Option<SystemTime>,
}

// SAFETY: moved once, from the thread that made it to the UI thread, and
// never shared. All but `Opened::animation` is plain data; that one holds a
// GIF or WebP decoder over an owned buffer, behind a boxed iterator that the
// `image` crate does not mark Send although nothing in it is tied to a thread.
unsafe impl Send for Prepared {}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Read an image and make its display pyramid: the slow part of opening one.
fn prepare(path: &Path, tr: &'static crate::i18n::Strings) -> Result<Prepared, String> {
    let modified = modified(path);
    let opened = open::open(path, tr)?;
    let mips = pixust_core::pyramid::mips(&opened.image);
    Ok(Prepared { opened, mips, modified })
}

/// An open image.
pub struct Loaded {
    pub path: Option<PathBuf>,
    pub original: RgbaImage,
    /// File name, for the status bar.
    pub name: Option<SharedString>,
    pyramid: Pyramid,
    meta: Metadata,
    /// Set while this is an animation; `original` is its current frame.
    animation: Option<Animation>,
    /// Pasted, and not in any file yet.
    unsaved: bool,
}

impl Loaded {
    /// Size after the document's orientation.
    pub fn size(&self, o: Orient) -> (u32, u32) {
        let (w, h) = self.original.dimensions();
        if o.rot % 2 == 1 { (h, w) } else { (w, h) }
    }
}

enum Drag {
    None,
    Pan(gpui::Point<Pixels>),
    Stroke(LiveStroke),
    Shape { shape: Shape, raw_end: Pt },
    /// The crop frame: `grip` dragged from `from`, the frame being `start` then.
    Crop { grip: crop::Grip, start: RectI, from: Pt },
    /// Moving annotation `index`; `to` is where the pointer is now.
    Move { index: usize, from: Pt, to: Pt },
}

/// A page shown in place of the editor.
pub enum Page {
    Settings(Entity<SettingsPage>),
    Batch(Entity<BatchPage>),
}

type ViewKey = ([u32; 3], [u32; 2]);

/// Points per frozen piece of a pencil stroke being drawn.
const CHUNK: usize = 64;
/// How much one mouse wheel notch zooms.
const ZOOM_PER_NOTCH: f32 = 1.25;

/// The stroke being drawn. An opaque stroke is split into pieces of
/// [`CHUNK`] points whose paths are built once (round joins make the seams
/// invisible); each frame only rebuilds the open tail, so a long stroke costs
/// the same per frame as a short one. A translucent stroke cannot be split
/// (overlaps would darken) and is rebuilt whole, from its own points.
struct LiveStroke {
    stroke: Stroke,
    frozen: Vec<gpui::Path>,
    /// Index of the first point not covered by `frozen` (shared with its last piece).
    frozen_upto: usize,
    key: Option<ViewKey>,
}

impl LiveStroke {
    fn new(stroke: Stroke) -> Self {
        Self { stroke, frozen: Vec::new(), frozen_upto: 0, key: None }
    }
}

struct PathCache {
    key: (u64, [u32; 3], [u32; 2]),
    /// With the index of the annotation each belongs to.
    paths: Vec<(usize, gpui::Path, Hsla)>,
}

pub struct Editor {
    pub focus: FocusHandle,
    pub img: Option<Loaded>,
    pub siblings: Vec<PathBuf>,
    /// Where the image is in `siblings`. Kept, as the toolbar asks on every
    /// change of the editor.
    index: Option<usize>,
    pub doc: Document,
    pub view: View,
    fit_pending: bool,
    /// The view is still fitted (no manual zoom or pan): refit on resize.
    auto_fit: bool,
    canvas_bounds: Bounds<Pixels>,
    pub tool: ActiveTool,
    pub styles: Styles,
    pub menu: Option<Menu>,
    /// When a menu was last closed by clicking outside it; stops the click
    /// on its own button from reopening it straight away.
    menu_closed: Option<(Menu, Instant)>,
    drag: Drag,
    shift: bool,
    space: bool,
    /// The crop rectangle being edited while the crop tool is active.
    pub crop_pending: Option<RectI>,
    /// What of the crop frame is under the pointer, or being dragged.
    pub crop_grip: crop::Grip,
    /// The annotation picked with the hand tool.
    selected: Option<usize>,
    /// Advances the animation; dropping it pauses.
    player: Option<Task<()>>,
    pub page: Option<Page>,
    cache: Option<PathCache>,
    stale_images: Vec<Arc<RenderImage>>,
    /// Bumped by each load, so that an earlier one finishing later is dropped.
    load_gen: u64,
    /// The image being read in the background.
    pub loading: Option<PathBuf>,
    /// The images before and after this one, read ahead.
    ahead: Vec<(PathBuf, Prepared)>,
    /// Being read ahead now.
    reading_ahead: Vec<PathBuf>,
    pub status: SharedString,
    pub first_frame_exit: bool,
    /// Toolbar and status bar views (set right after creation).
    pub chrome: Option<Chrome>,
    /// A capture started from the "+" button is running.
    pub capturing: bool,
    /// A newer version, found by the daily check: the settings button says so.
    pub update: Option<SharedString>,
}

impl Editor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            img: None,
            siblings: Vec::new(),
            index: None,
            doc: Document::default(),
            view: View::default(),
            fit_pending: true,
            auto_fit: true,
            canvas_bounds: Bounds::default(),
            tool: ActiveTool::Hand,
            styles: Styles::default(),
            menu: None,
            menu_closed: None,
            drag: Drag::None,
            shift: false,
            space: false,
            crop_pending: None,
            crop_grip: Default::default(),
            selected: None,
            player: None,
            page: None,
            cache: None,
            stale_images: Vec::new(),
            load_gen: 0,
            loading: None,
            ahead: Vec::new(),
            reading_ahead: Vec::new(),
            status: "".into(),
            first_frame_exit: false,
            chrome: None,
            capturing: false,
            update: pixust_win::update::stored().map(Into::into),
        }
    }

    // ---- files -----------------------------------------------------------

    /// Open an image now, before returning: at start, and for a capture.
    pub fn load(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.load_gen += 1;
        self.loading = None;
        let result = prepare(path, tr(cx));
        self.finish_load(path, result, window, cx);
    }

    /// Open an image, read in the background: the window stays responsive,
    /// and arrow keys pressed meanwhile move on from this one.
    pub fn go(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.load_gen += 1;
        let generation = self.load_gen;
        if let Some(prepared) = self.take_ahead(&path) {
            self.loading = None;
            self.finish_load(&path, Ok(prepared), window, cx);
            cx.notify();
            return;
        }
        self.loading = Some(path.clone());
        let t = tr(cx);
        let p = path.clone();
        let work = cx.background_spawn(async move { prepare(&p, t) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.load_gen == generation {
                    this.loading = None;
                    this.finish_load(&path, result, window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        // Say so if it takes a while.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update(cx, |this, cx| {
                if this.load_gen == generation && this.loading.is_some() {
                    this.status = t.loading.into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn finish_load(&mut self, path: &Path, result: Result<Prepared, String>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(p) => {
                // Navigating within the folder keeps the list; only rescan for a new folder
                // or a file the list does not know.
                if !self.siblings.iter().any(|s| s == path) {
                    self.siblings = files::siblings(path);
                }
                self.show(Some(path), p.opened, Some(p.mips), window, cx);
                self.read_ahead(cx);
            }
            Err(e) => self.status = fill(tr(cx).open_failed, &[&path.display().to_string(), &e]).into(),
        }
    }

    /// A read-ahead of `path`, if it is still what the file holds.
    fn take_ahead(&mut self, path: &Path) -> Option<Prepared> {
        let i = self.ahead.iter().position(|(p, _)| p == path)?;
        let (_, prepared) = self.ahead.remove(i);
        (prepared.modified.is_some() && prepared.modified == modified(path)).then_some(prepared)
    }

    /// The neighbours to read ahead: next first, as browsing goes forward.
    fn neighbours(&self) -> Vec<PathBuf> {
        let Some(i) = self.index else { return Vec::new() };
        [i.checked_add(1), i.checked_sub(1)].into_iter().flatten().filter_map(|j| self.siblings.get(j).cloned()).collect()
    }

    /// Read the images before and after this one, so that the arrow keys
    /// show them at once. Each holds a whole decoded image: only these two.
    fn read_ahead(&mut self, cx: &mut Context<Self>) {
        const MAX_FILE: u64 = 64 << 20;
        let want = self.neighbours();
        self.ahead.retain(|(p, _)| want.contains(p));
        for path in want {
            if self.ahead.iter().any(|(p, _)| *p == path)
                || self.reading_ahead.contains(&path)
                || std::fs::metadata(&path).map_or(true, |m| m.len() > MAX_FILE)
            {
                continue;
            }
            self.reading_ahead.push(path.clone());
            let t = tr(cx);
            let p = path.clone();
            let work = cx.background_spawn(async move { prepare(&p, t) });
            cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, _| {
                    this.reading_ahead.retain(|p| *p != path);
                    if let Ok(prepared) = result
                        && this.neighbours().contains(&path)
                    {
                        this.ahead.push((path, prepared));
                    }
                });
            })
            .detach();
        }
    }

    /// Start editing an image. `path` is `None` for a pasted one.
    /// `mips`: the display pyramid's levels, if already made.
    fn show(&mut self, path: Option<&Path>, opened: Opened, mips: Option<Vec<RgbaImage>>, window: &mut Window, cx: &mut Context<Self>) {
        self.release_gpu();
        let name = match path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => tr(cx).pasted_name.to_string(),
        };
        window.set_window_title(&format!("{name} - Pixust"));
        self.img = Some(Loaded {
            path: path.map(Path::to_path_buf),
            name: Some(name.into()),
            pyramid: mips.map_or_else(|| Pyramid::new(&opened.image), Pyramid::with_mips),
            original: opened.image,
            meta: opened.meta,
            animation: opened.animation,
            unsaved: path.is_none(),
        });
        self.find_index();
        self.doc = Document::default();
        self.drag = Drag::None;
        self.selected = None;
        self.crop_pending = None;
        if self.tool == ActiveTool::Crop {
            self.tool = ActiveTool::Hand;
        }
        self.fit_pending = true;
        self.cache = None;
        self.status = "".into();
        self.play(cx);
    }

    /// Ctrl+V: an image, or an image file copied in Explorer.
    pub fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pasted = match pixust_win::paste() {
            Ok(Some(Pasted::Image(image))) => Ok(image),
            Ok(Some(Pasted::Files(paths))) if paths.iter().any(|p| files::is_image(p)) => Err(paths),
            Ok(_) => {
                self.status = tr(cx).paste_empty.into();
                return;
            }
            Err(e) => {
                self.status = fill(tr(cx).paste_failed, &[&e]).into();
                return;
            }
        };
        match pasted {
            Ok(image) => self.confirm_discard(window, cx, move |this, window, cx| {
                let opened = Opened { image, meta: Metadata::default(), animation: None };
                // Not part of the folder that was being browsed.
                this.siblings.clear();
                this.show(None, opened, None, window, cx);
            }),
            Err(paths) => self.open_paths(paths, window, cx),
        }
    }

    /// Open one image, or take several, or a folder, to the batch page.
    fn open_paths(&mut self, mut paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        paths.retain(|p| files::is_image(p) || p.is_dir());
        match paths.len() {
            0 => {}
            1 if !paths[0].is_dir() => {
                let p = paths[0].clone();
                self.confirm_discard(window, cx, move |this, window, cx| this.go(p, window, cx))
            }
            _ => self.open_batch(paths, window, cx),
        }
    }

    // ---- animation ---------------------------------------------------------

    /// `None`: not an animation.
    pub fn playing(&self) -> Option<bool> {
        self.img.as_ref()?.animation.as_ref().map(|_| self.player.is_some())
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        match self.player {
            Some(_) => self.player = None,
            None => self.play(cx),
        }
    }

    fn play(&mut self, cx: &mut Context<Self>) {
        self.player = None;
        let Some(mut delay) = self.img.as_ref().and_then(|i| i.animation.as_ref()).map(|a| a.delay) else { return };
        self.player = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(delay).await;
                match this.update(cx, |e, cx| e.next_frame(cx)) {
                    Ok(Some(next)) => delay = next,
                    _ => return,
                }
            }
        }));
    }

    fn next_frame(&mut self, cx: &mut Context<Self>) -> Option<std::time::Duration> {
        let img = self.img.as_mut()?;
        let animation = img.animation.as_mut()?;
        img.original = animation.next_frame()?;
        let delay = animation.delay;
        let old = std::mem::replace(&mut img.pyramid, Pyramid::new(&img.original));
        self.stale_images.extend(old.into_images());
        cx.notify();
        Some(delay)
    }

    // ---- pages ---------------------------------------------------------------

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ed = cx.weak_entity();
        let page = cx.new(|cx| SettingsPage::new(ed, cx));
        window.focus(&page.read(cx).focus.clone(), cx);
        self.menu = None;
        self.page = Some(Page::Settings(page));
    }

    pub fn open_batch(&mut self, files: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let ed = cx.weak_entity();
        let page = cx.new(|cx| BatchPage::new(ed, files, cx));
        window.focus(&page.read(cx).focus.clone(), cx);
        self.menu = None;
        self.page = Some(Page::Batch(page));
    }

    pub fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = None;
        self.refresh_update();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // --------------------------------------------------------------------------

    /// After an update: start the new version on the same image (or the
    /// settings page) and close this window, asking first about unsaved edits.
    pub fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_discard(window, cx, |this, window, _| {
            let Some(layout) = pixust_win::install::Layout::current_user() else { return };
            let mut cmd = std::process::Command::new(layout.dir.join(pixust_win::install::EDITOR));
            match this.img.as_ref().and_then(|i| i.path.clone()) {
                Some(path) => cmd.arg(path),
                None => cmd.arg("--settings"),
            };
            // Before the new one starts, so that it opens where this one is.
            remember_window(window);
            match cmd.spawn() {
                Ok(_) => window.remove_window(),
                // Stay open, and say why.
                Err(e) => this.status = e.to_string().into(),
            }
        });
    }

    /// Read again what the last update check found.
    pub fn refresh_update(&mut self) {
        self.update = pixust_win::update::stored().map(Into::into);
    }

    /// Edits, or a pasted image, that would be lost.
    pub fn is_unsaved(&self) -> bool {
        self.doc.is_dirty() || self.img.as_ref().is_some_and(|i| i.unsaved)
    }

    fn release_gpu(&mut self) {
        if let Some(img) = self.img.take() {
            self.stale_images.extend(img.pyramid.into_images());
        }
    }

    pub fn index(&self) -> Option<usize> {
        self.index
    }

    /// After a change of the image's path or of `siblings`.
    fn find_index(&mut self) {
        let path = self.img.as_ref().and_then(|i| i.path.as_ref());
        self.index = path.and_then(|p| self.siblings.iter().position(|s| s == p));
    }

    /// Run `then` now, or after the user agrees to drop unsaved edits.
    fn confirm_discard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.is_unsaved() {
            then(self, window, cx);
            return;
        }
        let t = tr(cx);
        let answer =
            window.prompt(PromptLevel::Warning, t.discard_title, Some(t.discard_detail), &ui::prompt_buttons(t), cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    then(this, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn navigate(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.siblings.is_empty() {
            return;
        }
        let n = self.siblings.len() as isize;
        // From the image on its way, if one is: pressing again moves on.
        let target = self.loading.as_ref().and_then(|l| self.siblings.iter().position(|s| s == l));
        let i = target.or(self.index).map(|i| i as isize).unwrap_or(-1);
        let next = match delta {
            isize::MIN => 0,
            isize::MAX => n - 1,
            d => (i + d).clamp(0, n - 1),
        };
        if next == i {
            return;
        }
        let path = self.siblings[next as usize].clone();
        self.confirm_discard(window, cx, move |this, window, cx| this.go(path, window, cx));
    }

    pub fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = crate::open::ask_images(window, cx, tr(cx).open_title, false);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(p) = rx.await.into_iter().next() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.confirm_discard(window, cx, move |this, window, cx| this.go(p, window, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn on_drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paths(paths.paths().to_vec(), window, cx);
    }

    /// The "+" button: hide the window, let the user pick an area with the
    /// daemon's overlay (`pixust-daemon --capture-once`), then open the shot.
    /// The capture is saved and copied exactly as with the hotkey.
    pub fn capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.capturing {
            return;
        }
        self.menu = None;
        self.confirm_discard(window, cx, |this, window, cx| this.start_capture(window, cx));
    }

    fn start_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = ui::hwnd(window) else { return };
        let Some(exe) = daemon_exe() else {
            let t = tr(cx);
            self.status = fill(t.capture_failed, &[t.daemon_missing]).into();
            cx.notify();
            return;
        };
        // Our own window must not be in the shot.
        pixust_win::window::hide(hwnd);
        self.capturing = true;
        let pid = std::process::id().to_string();
        let run = cx.background_executor().spawn(async move {
            std::process::Command::new(exe).args(["--capture-once", "--parent-pid", &pid]).output()
        });
        cx.spawn_in(window, async move |this, cx| {
            let out = run.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.capturing = false;
                pixust_win::window::show_and_focus(hwnd);
                let t = tr(cx);
                match out {
                    Ok(o) if o.status.success() => {
                        let path = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
                        this.load(&path, window, cx);
                        // Saved, but not on the clipboard.
                        if !o.stderr.is_empty() {
                            this.status = String::from_utf8_lossy(&o.stderr).trim().to_string().into();
                        }
                    }
                    // Cancelled with Esc.
                    Ok(o) if o.status.code() == Some(1) => {}
                    Ok(o) => {
                        this.status = fill(t.capture_failed, &[String::from_utf8_lossy(&o.stderr).trim()]).into()
                    }
                    Err(e) => this.status = fill(t.capture_failed, &[&e.to_string()]).into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn flattened(&self) -> Option<RgbaImage> {
        let img = self.img.as_ref()?;
        Some(render::flatten(&img.original, self.doc.state()))
    }

    pub fn copy(&mut self, cx: &App) {
        let Some(out) = self.flattened() else { return };
        let png = files::encode_png(&out);
        let t = tr(cx);
        self.status = match pixust_win::copy_image(&out, Some(&png)) {
            Ok(()) => t.copied.into(),
            Err(e) => fill(t.copy_failed, &[&e]).into(),
        };
    }

    fn write_over(&self) -> Option<PathBuf> {
        let img = self.img.as_ref()?;
        // Writing a single frame over an animation would destroy it.
        let path = img.path.as_ref().filter(|_| img.animation.is_none())?;
        files::is_writable(&files::ext_of(path)).then(|| path.clone())
    }

    /// Ctrl+S: write over the opened file. Asks where to save instead if that
    /// is not possible (a pasted image, or a format we can only read).
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.img.is_none() {
            return;
        }
        let Some(path) = self.write_over() else {
            self.save_as("png", window, cx);
            return;
        };
        let t = tr(cx);
        if !self.doc.differs_from_file() {
            self.status = t.no_changes.into();
            return;
        }
        if !prefs(cx).edit.confirm_overwrite {
            self.write_file(&path, window, cx);
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let buttons =
            [PromptButton::ok(t.overwrite), PromptButton::new(t.save_copy), PromptButton::cancel(t.cancel_button)];
        let title = fill(t.overwrite_title, &[&name]);
        let answer = window.prompt(PromptLevel::Warning, &title, Some(t.overwrite_detail), &buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(0) => this.write_file(&path, window, cx),
                    Ok(1) => this.save_as(&files::ext_of(&path), window, cx),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ctrl+Shift+S: ask where to save, in the file's own format if we can.
    pub fn save_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ext = self.write_over().map(|p| files::ext_of(&p)).unwrap_or_else(|| "png".into());
        self.save_as(&ext, window, cx);
    }

    /// Ask where to save, in the format `ext`. This is also how files are
    /// converted between formats.
    pub fn save_as(&mut self, ext: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(img) = &self.img else { return };
        let (dir, stem) = match &img.path {
            Some(p) => (
                p.parent().map(Path::to_path_buf).unwrap_or_else(pixust_win::screenshot_dir),
                p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into()),
            ),
            None => (pixust_win::screenshot_dir(), "image".into()),
        };
        let same_ext = img.path.as_ref().is_some_and(|p| files::ext_of(p) == ext);
        let name = if img.path.is_some() && (*self.doc.state() != Default::default() || same_ext) {
            format!("{stem}_edited.{ext}")
        } else {
            format!("{stem}.{ext}")
        };
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let ext = ext.to_string();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.save_to(path, &ext, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Save to the path typed in the dialog. If it names a format we cannot
    /// write, use `ext` instead of writing other bytes under that name.
    fn save_to(&mut self, path: PathBuf, ext: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = files::ext_of(&path);
        if files::is_writable(&typed) {
            self.write_file(&path, window, cx);
            return;
        }
        let path = if files::is_image(&path) {
            path.with_extension(ext)
        } else {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            path.with_file_name(format!("{}.{ext}", name.trim_end_matches('.')))
        };
        if !path.exists() {
            self.write_file(&path, window, cx);
            return;
        }
        // The dialog only asked about the name as it was typed.
        let t = tr(cx);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let buttons = [PromptButton::ok(t.overwrite), PromptButton::cancel(t.cancel_button)];
        let title = fill(t.overwrite_title, &[&name]);
        let answer = window.prompt(PromptLevel::Warning, &title, Some(t.exists_detail), &buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.write_file(&path, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn write_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let t = tr(cx);
        let (Some(out), Some(img)) = (self.flattened(), &mut self.img) else { return };
        let mut meta = img.meta.clone();
        let state = self.doc.state();
        if state.crop.is_some() || !state.annotations.is_empty() {
            // Cameras hide further previews in there: they would still show
            // what was cropped away or covered up.
            meta.exif = None;
        }
        if let Err(e) = files::save(&out, path, &open::save_options(&prefs(cx).edit), &meta) {
            self.status = fill(t.save_failed, &[&e.to_string()]).into();
            return;
        }
        let adopted = img.unsaved;
        if adopted {
            // A pasted image now has a file of its own.
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            window.set_window_title(&format!("{name} - Pixust"));
            img.unsaved = false;
            img.path = Some(path.to_path_buf());
            img.name = Some(name.into());
        }
        let overwrote = img.path.as_deref() == Some(path);
        self.doc.mark_saved(overwrote);
        self.status = fill(t.saved, &[&path.display().to_string()]).into();
        if let Some(cur) = &img.path
            && cur.parent() == path.parent()
        {
            self.siblings = files::siblings(cur);
        }
        self.find_index();
    }

    /// Window close: ask first if there are unsaved edits.
    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Alt+F4 over a question: answer that first.
        if window.has_active_prompt() {
            return false;
        }
        if !self.is_unsaved() {
            remember_window(window);
            return true;
        }
        self.confirm_discard(window, cx, |this, window, _| {
            this.img = None;
            this.doc = Document::default();
            remember_window(window);
            window.remove_window();
        });
        false
    }

    // ---- view ------------------------------------------------------------

    /// The part of the image shown: the crop, except while cropping.
    fn region(&self) -> Option<RectI> {
        let img = self.img.as_ref()?;
        let (w, h) = img.size(self.doc.state().orient);
        match (self.tool, self.doc.state().crop) {
            (ActiveTool::Crop, _) | (_, None) => Some(RectI { x: 0, y: 0, w, h }),
            (_, Some(c)) => Some(c),
        }
    }

    pub fn fit(&mut self, window: &Window) {
        let Some(r) = self.region() else { return };
        let b = self.canvas_bounds.size;
        let mut v = View::fit(
            r.w as f32,
            r.h as f32,
            b.width.as_f32(),
            b.height.as_f32(),
            24.0,
            1.0 / window.scale_factor(),
        );
        v.origin_x -= r.x as f32 * v.zoom;
        v.origin_y -= r.y as f32 * v.zoom;
        self.view = v;
        self.fit_pending = false;
        self.auto_fit = true;
    }

    pub fn zoom_to(&mut self, zoom: f32) {
        let b = self.canvas_bounds.size;
        self.view.zoom_at(b.width.as_f32() / 2.0, b.height.as_f32() / 2.0, zoom / self.view.zoom);
        self.auto_fit = false;
    }

    pub fn device_zoom(&self, window: &Window) -> f32 {
        self.view.zoom * window.scale_factor()
    }

    fn local(&self, p: gpui::Point<Pixels>) -> (f32, f32) {
        ((p.x - self.canvas_bounds.origin.x).as_f32(), (p.y - self.canvas_bounds.origin.y).as_f32())
    }

    fn image_point(&self, p: gpui::Point<Pixels>) -> Pt {
        let (x, y) = self.local(p);
        self.view.to_image(x, y)
    }

    // ---- tools and menus ---------------------------------------------------

    pub fn set_tool(&mut self, tool: ActiveTool) {
        if tool != ActiveTool::Hand {
            self.selected = None;
        }
        if self.tool == ActiveTool::Crop && tool != ActiveTool::Crop {
            self.crop_pending = None;
            self.fit_pending = true;
        }
        if tool == ActiveTool::Crop && self.tool != ActiveTool::Crop {
            // The frame starts around the whole image, or the crop made before.
            self.crop_pending = self.doc.state().crop.or(self.full_rect());
            self.crop_grip = Default::default();
            self.fit_pending = true;
        }
        self.tool = tool;
    }

    /// Toolbar click on a tool with a menu: select it and toggle its menu.
    pub fn tool_button(&mut self, tool: ActiveTool, menu: Menu) {
        self.set_tool(tool);
        let just_closed = self.menu_closed.is_some_and(|(m, t)| m == menu && t.elapsed().as_millis() < 300);
        self.menu = if self.menu == Some(menu) || just_closed { None } else { Some(menu) };
        self.menu_closed = None;
    }

    pub fn toggle_menu(&mut self, menu: Menu) {
        let just_closed = self.menu_closed.is_some_and(|(m, t)| m == menu && t.elapsed().as_millis() < 300);
        self.menu = if self.menu == Some(menu) || just_closed { None } else { Some(menu) };
        self.menu_closed = None;
    }

    pub fn close_menu_from_outside(&mut self) {
        if let Some(m) = self.menu.take() {
            self.menu_closed = Some((m, Instant::now()));
        }
    }

    pub fn apply_crop(&mut self) {
        if self.tool != ActiveTool::Crop {
            return;
        }
        let full = self.img.as_ref().map(|i| i.size(self.doc.state().orient));
        // A crop covering the whole image is no crop.
        let crop = self.crop_pending.filter(|c| Some((c.w, c.h)) != full || c.x != 0 || c.y != 0);
        self.doc.set_crop(crop);
        self.set_tool(ActiveTool::Hand);
    }

    // ---- commands bound to actions ------------------------------------------

    pub fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.drag, Drag::None) && self.doc.undo() {
            self.after_geometry_change();
        }
        cx.notify();
    }

    pub fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.drag, Drag::None) && self.doc.redo() {
            self.after_geometry_change();
        }
        cx.notify();
    }

    /// Orientation or crop may have changed: refit unless nothing visible moved.
    fn after_geometry_change(&mut self) {
        self.selected = None;
        // It may name a step that is no longer the last one.
        self.status = "".into();
        self.fit_pending = true;
        if self.tool == ActiveTool::Crop {
            self.crop_pending = self.doc.state().crop.or(self.full_rect());
        }
    }

    /// The whole image, after orientation.
    fn full_rect(&self) -> Option<RectI> {
        let (w, h) = self.img.as_ref()?.size(self.doc.state().orient);
        Some(RectI { x: 0, y: 0, w, h })
    }

    /// What of the crop frame is under a window point.
    fn crop_grip_at(&self, p: gpui::Point<Pixels>) -> crop::Grip {
        let Some(c) = self.crop_pending else { return crop::Grip::New };
        let lo = self.view.to_screen(Pt::new(c.x as f32, c.y as f32));
        let hi = self.view.to_screen(Pt::new((c.x + c.w) as f32, (c.y + c.h) as f32));
        crop::grip_at(lo, hi, self.local(p))
    }

    pub fn rotate(&mut self, cw: bool) {
        // What is being drawn has points in the old orientation.
        if !matches!(self.drag, Drag::None) {
            return;
        }
        if self.tool == ActiveTool::Crop {
            self.apply_crop();
        }
        self.selected = None;
        let Some(img) = &self.img else { return };
        let (w, h) = img.size(self.doc.state().orient);
        if cw {
            self.doc.rotate_cw(w, h);
        } else {
            self.doc.rotate_ccw(w, h);
        }
        self.fit_pending = true;
    }

    pub fn flip(&mut self) {
        if !matches!(self.drag, Drag::None) {
            return;
        }
        if self.tool == ActiveTool::Crop {
            self.apply_crop();
        }
        self.selected = None;
        let Some(img) = &self.img else { return };
        let (w, _) = img.size(self.doc.state().orient);
        self.doc.flip_h(w);
        self.fit_pending = true;
    }

    pub fn escape(&mut self) {
        if self.menu.take().is_some() {
            return;
        }
        if !matches!(self.drag, Drag::None) {
            // A frame being dragged goes back to where it was.
            if let Drag::Crop { start, .. } = self.drag {
                self.crop_pending = Some(start);
            }
            self.drag = Drag::None;
            return;
        }
        if self.tool != ActiveTool::Hand {
            self.set_tool(ActiveTool::Hand);
        }
        self.selected = None;
    }

    pub fn has_selection(&self) -> bool {
        self.selected.is_some()
    }

    /// Delete the image's file: to the Recycle Bin (asking first about
    /// unsaved edits), or for good after asking.
    pub fn delete_file(&mut self, permanent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.img.as_ref().and_then(|i| i.path.clone()) else { return };
        if !matches!(self.drag, Drag::None) {
            return;
        }
        if !permanent {
            self.confirm_discard(window, cx, move |this, window, cx| this.remove_file(&path, false, window, cx));
            return;
        }
        let t = tr(cx);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let answer = window.prompt(
            PromptLevel::Critical,
            &fill(t.delete_title, &[&name]),
            Some(t.delete_detail),
            &[PromptButton::ok(t.delete_button), PromptButton::cancel(t.cancel_button)],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.remove_file(&path, true, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn remove_file(&mut self, path: &Path, permanent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let result = if permanent {
            remove_for_good(path).map(|_| true).map_err(|e| e.to_string())
        } else {
            pixust_win::recycle(path, ui::hwnd(window))
        };
        match result {
            Ok(true) => self.after_removed(path, window, cx),
            // Windows asked about deleting it for good, and the answer was no.
            Ok(false) => {}
            Err(e) if e.is_empty() => self.status = tr(cx).delete_failed_plain.into(),
            Err(e) => self.status = fill(tr(cx).delete_failed, &[&e]).into(),
        }
    }

    /// On to the image that took its place in the folder, or the one before
    /// if it was the last; nothing if it was the only one.
    fn after_removed(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.siblings.iter().position(|s| same_file(s, path));
        self.siblings.retain(|s| !same_file(s, path));
        self.ahead.retain(|(p, _)| !same_file(p, path));
        let next = at.and_then(|i| self.siblings.get(i).or_else(|| self.siblings.get(i.checked_sub(1)?))).cloned();
        // Gone at once, also while the next one loads (or if it fails to).
        self.release_gpu();
        self.doc = Document::default();
        self.selected = None;
        self.crop_pending = None;
        if self.tool == ActiveTool::Crop {
            self.tool = ActiveTool::Hand;
        }
        self.index = None;
        self.status = "".into();
        window.set_window_title("Pixust");
        if let Some(p) = next {
            self.go(p, window, cx);
        }
    }

    /// Delete the selected annotation.
    pub fn delete_selected(&mut self) {
        if matches!(self.drag, Drag::None)
            && let Some(i) = self.selected.take()
        {
            self.doc.remove(i);
            self.status = "".into();
        }
    }

    /// The topmost annotation under an image point, with some slack around it.
    fn annotation_at(&self, p: Pt) -> Option<usize> {
        let r = self.region()?;
        let inside = p.x >= r.x as f32 && p.y >= r.y as f32 && p.x < (r.x + r.w) as f32 && p.y < (r.y + r.h) as f32;
        if !inside {
            return None;
        }
        self.doc.annotations().iter().rposition(|a| hit::hit(a, p, 5.0 / self.view.zoom))
    }

    // ---- input ---------------------------------------------------------------

    pub fn set_modifiers(&mut self, shift: bool) {
        self.shift = shift;
    }

    pub fn set_space(&mut self, down: bool) {
        self.space = down;
    }

    pub fn on_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // A click outside an open menu only closes the menu.
        let just_closed = self.menu_closed.is_some_and(|(_, t)| t.elapsed().as_millis() < 150);
        if self.menu.is_some() || just_closed {
            self.close_menu_from_outside();
            cx.notify();
            return;
        }
        if self.img.is_none() {
            return;
        }
        let pan = ev.button == MouseButton::Middle
            || (ev.button == MouseButton::Left && (self.space || self.tool == ActiveTool::Hand));
        if ev.button == MouseButton::Left && !self.space && self.tool == ActiveTool::Hand {
            let p = self.image_point(ev.position);
            self.selected = self.annotation_at(p);
            cx.notify();
            if let Some(index) = self.selected {
                self.player = None;
                self.drag = Drag::Move { index, from: p, to: p };
                return;
            }
        }
        if pan {
            self.drag = Drag::Pan(ev.position);
            return;
        }
        if ev.button != MouseButton::Left {
            return;
        }
        // Draw on the frame that is showing.
        self.player = None;
        self.status = "".into();
        let p = self.image_point(ev.position);
        let zoom = self.view.zoom;
        self.drag = match self.tool {
            ActiveTool::Pen(kind) => {
                let style = self.styles.pen(kind);
                Drag::Stroke(LiveStroke::new(Stroke {
                    tool: kind,
                    color: Rgba::rgb(style.color),
                    width: style.width / zoom,
                    points: vec![p],
                }))
            }
            ActiveTool::Shape => Drag::Shape {
                shape: Shape {
                    kind: self.styles.shape_kind,
                    tool: Tool::Pencil,
                    color: Rgba::rgb(self.styles.shape.color),
                    width: self.styles.shape.width / zoom,
                    a: p,
                    b: p,
                },
                raw_end: p,
            },
            ActiveTool::Crop => {
                let Some(start) = self.crop_pending.or(self.full_rect()) else { return };
                let grip = self.crop_grip_at(ev.position);
                self.crop_grip = grip;
                Drag::Crop { grip, start, from: p }
            }
            ActiveTool::Hand => Drag::None,
        };
        cx.notify();
    }

    pub fn on_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.shift = ev.modifiers.shift;
        if matches!(self.drag, Drag::None) {
            // The cursor shows what a press would grab.
            if self.tool == ActiveTool::Crop && self.img.is_some() {
                let grip = self.crop_grip_at(ev.position);
                if grip != self.crop_grip {
                    self.crop_grip = grip;
                    cx.notify();
                }
            }
            return;
        }
        if ev.pressed_button.is_none() {
            // The button was released outside the window.
            self.finish_drag(cx);
            cx.notify();
            return;
        }
        let p = self.image_point(ev.position);
        let size = self.img.as_ref().map(|i| i.size(self.doc.state().orient)).unwrap_or((1, 1));
        let shift = self.shift;
        let zoom = self.view.zoom;
        let mut crop_to = None;
        match &mut self.drag {
            Drag::Pan(last) => {
                let d = ev.position - *last;
                self.view.pan(d.x.as_f32(), d.y.as_f32());
                self.auto_fit = false;
                *last = ev.position;
            }
            Drag::Stroke(s) => s.stroke.push(p),
            Drag::Move { to, .. } => *to = p,
            Drag::Shape { shape, raw_end } => {
                *raw_end = p;
                shape.b = if shift { Shape::constrain(shape.kind, shape.a, p) } else { p };
            }
            &mut Drag::Crop { grip, start, from } => {
                // A click outside the frame keeps it; only a drag draws a new one.
                if grip != crop::Grip::New || (p.x - from.x).hypot(p.y - from.y) * zoom >= 3.0 {
                    crop_to = crop::drag(grip, start, from, p, size, crop::MIN_SIDE / zoom);
                }
            }
            Drag::None => {}
        }
        if crop_to.is_some() {
            self.crop_pending = crop_to;
        }
        cx.notify();
    }

    pub fn on_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_drag(cx);
        cx.notify();
    }

    fn finish_drag(&mut self, cx: &App) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Stroke(s) => {
                let shape = if prefs(cx).edit.recognize_shapes {
                    recognize::recognize(&s.stroke, self.view.zoom)
                } else {
                    None
                };
                self.doc.push(Annotation::Stroke(s.stroke));
                if let Some(shape) = shape {
                    // A step of its own: undo brings the freehand stroke back.
                    let t = tr(cx);
                    self.status = fill(t.recognized, &[t.shape_kind(shape.kind)]).into();
                    self.doc.replace(self.doc.annotations().len() - 1, Annotation::Shape(shape));
                }
            }
            Drag::Move { index, from, to } => {
                let (dx, dy) = (to.x - from.x, to.y - from.y);
                // A click with a slight tremor only selects.
                if dx.hypot(dy) * self.view.zoom >= 3.0
                    && let Some(a) = self.doc.annotations().get(index)
                {
                    let moved = a.translated(dx, dy);
                    self.doc.replace(index, moved);
                    self.status = "".into();
                }
            }
            Drag::Shape { shape, .. } => {
                let (dx, dy) = (shape.b.x - shape.a.x, shape.b.y - shape.a.y);
                // Ignore clicks that did not drag.
                if (dx * dx + dy * dy).sqrt() * self.view.zoom >= 3.0 {
                    self.doc.push(Annotation::Shape(shape));
                }
            }
            Drag::Pan(_) | Drag::Crop { .. } | Drag::None => {}
        }
    }

    pub fn on_scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // One wheel notch zooms by the same step whatever number of lines the
        // user has Windows scroll per notch.
        let notches = match ev.delta {
            ScrollDelta::Lines(p) => p.y / pixust_win::wheel_scroll_lines().max(1) as f32,
            ScrollDelta::Pixels(p) => p.y.as_f32() / 120.0,
        };
        let (x, y) = self.local(ev.position);
        self.view.zoom_at(x, y, ZOOM_PER_NOTCH.powf(notches));
        self.auto_fit = false;
        cx.notify();
    }

    // ---- painting --------------------------------------------------------------

    pub fn paint_canvas(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        crate::perf::paint(|| self.paint_canvas_inner(bounds, window, cx));
    }

    fn paint_canvas_inner(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        for img in self.stale_images.drain(..) {
            let _ = window.drop_image(img);
        }
        if bounds.size != self.canvas_bounds.size {
            if self.auto_fit {
                // First layout or window resized: keep the image fitted.
                self.fit_pending = true;
            } else {
                // Zoomed or panned by hand: what was in the middle stays there.
                let wh = |s: gpui::Size<Pixels>| (s.width.as_f32(), s.height.as_f32());
                self.view.resize(wh(self.canvas_bounds.size), wh(bounds.size));
            }
        }
        self.canvas_bounds = bounds;
        let Some(region) = self.region() else { return };

        // Orientation changed (rotate, flip, undo): drop the display tiles;
        // the level on screen is rebuilt below.
        let orient = self.doc.state().orient;
        if let Some(img) = &mut self.img {
            let old = img.pyramid.set_orient(orient);
            if !old.is_empty() {
                self.stale_images.extend(old);
                self.cache = None;
            }
        }
        if self.fit_pending {
            let before = self.view.zoom;
            self.fit(window);
            if self.view.zoom != before {
                // The zoom label in the status bar was laid out with the old zoom.
                // (`window.refresh()` is ignored while drawing.)
                let id = cx.entity_id();
                window.on_next_frame(move |_, cx| cx.notify(id));
            }
        }

        let v = self.view;
        let o = bounds.origin;
        let to_screen = move |p: Pt| {
            let (x, y) = v.to_screen(p);
            point(o.x + px(x), o.y + px(y))
        };
        let rect_screen = |r: RectI| {
            Bounds::from_corners(
                to_screen(Pt::new(r.x as f32, r.y as f32)),
                to_screen(Pt::new((r.x + r.w) as f32, (r.y + r.h) as f32)),
            )
        };
        let visible = rect_screen(region).intersect(&bounds);

        // Image tiles from the best pyramid level, clipped to the region.
        let device_zoom = self.device_zoom(window);
        if let Some(img) = &mut self.img {
            let i = img.pyramid.pick(device_zoom);
            let level = img.pyramid.level(i, &img.original);
            for t in &level.tiles {
                let clip = Bounds::from_corners(
                    to_screen(Pt::new(t.x, t.y)),
                    to_screen(Pt::new(t.x + t.w, t.y + t.h)),
                )
                .intersect(&visible);
                if clip.size.width <= px(0.) || clip.size.height <= px(0.) {
                    continue;
                }
                let padded = Bounds::from_corners(
                    to_screen(Pt::new(t.px, t.py)),
                    to_screen(Pt::new(t.px + t.pw, t.py + t.ph)),
                );
                let _ = window.paint_image(clip, padded, Default::default(), t.image.clone(), 0, false);
            }
        }

        // Annotations: cached paths, rebuilt only when the document or the
        // view changes.
        let view_key: ViewKey = (
            [v.zoom.to_bits(), v.origin_x.to_bits(), v.origin_y.to_bits()],
            [o.x.as_f32().to_bits(), o.y.as_f32().to_bits()],
        );
        let key = (self.doc.revision(), view_key.0, view_key.1);
        if self.cache.as_ref().is_none_or(|c| c.key != key) {
            let paths = self
                .doc
                .annotations()
                .iter()
                .enumerate()
                .flat_map(|(i, a)| annotation_paths(a, v.zoom, &to_screen).into_iter().map(move |(p, c)| (i, p, c)))
                .collect();
            self.cache = Some(PathCache { key, paths });
        }

        // The annotation being drawn, built from its own points.
        let mut live: Vec<(gpui::Path, Hsla)> = Vec::new();
        match &mut self.drag {
            Drag::Stroke(ls) => {
                let s = &ls.stroke;
                let color = Hsla::from(rgb(s.color.to_hex())).opacity(s.tool.layer_opacity());
                let opaque = s.tool.layer_opacity() >= 1.0;
                if ls.key != Some(view_key) {
                    // Zoomed or panned mid-stroke: screen positions changed.
                    ls.frozen.clear();
                    ls.frozen_upto = 0;
                    ls.key = Some(view_key);
                }
                if opaque {
                    while s.points.len() - ls.frozen_upto > CHUNK + 1 {
                        let piece = &s.points[ls.frozen_upto..=ls.frozen_upto + CHUNK];
                        ls.frozen.extend(polyline_path(piece, s.width, false, v.zoom, &to_screen));
                        ls.frozen_upto += CHUNK;
                    }
                }
                live.extend(ls.frozen.iter().map(|p| (p.clone(), color)));
                live.extend(
                    polyline_path(&s.points[ls.frozen_upto..], s.width, false, v.zoom, &to_screen).map(|p| (p, color)),
                );
            }
            Drag::Shape { shape, .. } => {
                // Two points: building it whole each frame is cheap.
                let a = Annotation::Shape(shape.clone());
                live = annotation_paths(&a, v.zoom, &to_screen);
            }
            _ => {}
        }
        // The annotation being moved is drawn at its new place, in its own
        // position in the stack.
        let moving = match self.drag {
            Drag::Move { index, from, to } => {
                self.doc.annotations().get(index).map(|a| (index, a.translated(to.x - from.x, to.y - from.y)))
            }
            _ => None,
        };
        let moved_paths = moving.as_ref().map(|(_, a)| annotation_paths(a, v.zoom, &to_screen)).unwrap_or_default();
        let selection = self.selected.and_then(|i| match &moving {
            Some((_, a)) => hit::extent(a),
            None => self.doc.annotations().get(i).and_then(|a| hit::extent(a)),
        });
        let cached = self.cache.as_ref().map(|c| c.paths.as_slice()).unwrap_or_default();
        window.with_content_mask(Some(ContentMask { bounds: visible }), |window| {
            let lifted = moving.as_ref().map(|m| m.0);
            let below = cached.iter().filter(|c| lifted.is_none_or(|i| c.0 < i));
            let above = cached.iter().filter(|c| lifted.is_some_and(|i| c.0 > i));
            let plain = |c: &(usize, gpui::Path, Hsla)| (c.1.clone(), c.2);
            for (path, color) in below.map(plain).chain(moved_paths).chain(above.map(plain)).chain(live) {
                window.paint_path(path, color);
            }
        });
        if let Some((lo, hi)) = selection {
            let pad = point(px(5.), px(5.));
            let frame = Bounds::from_corners(to_screen(lo) - pad, to_screen(hi) + pad);
            let accent = ui::theme(window, cx).accent;
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(quad(
                    frame,
                    px(4.),
                    gpui::transparent_black(),
                    px(1.5),
                    accent,
                    BorderStyle::Dashed,
                ));
            });
        }

        // Crop tool: dim outside the frame; outline it, with handles at its
        // corners and edges, and thirds while it is being dragged.
        if self.tool == ActiveTool::Crop
            && let Some(c) = self.crop_pending
        {
            let dragging = matches!(self.drag, Drag::Crop { .. });
            let r = rect_screen(c);
            let full = rect_screen(region);
            let shade = Hsla::from(rgb(0x000000)).opacity(0.55);
            let parts = [
                Bounds::from_corners(full.origin, point(full.right(), r.top())),
                Bounds::from_corners(point(full.left(), r.bottom()), full.bottom_right()),
                Bounds::from_corners(point(full.left(), r.top()), point(r.left(), r.bottom())),
                Bounds::from_corners(point(r.right(), r.top()), point(full.right(), r.bottom())),
            ];
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for p in parts {
                    if p.size.width > px(0.) && p.size.height > px(0.) {
                        window.paint_quad(quad(p, px(0.), shade, px(0.), gpui::transparent_black(), Default::default()));
                    }
                }
                let white = Hsla::from(rgb(0xFFFFFF));
                let mut fill = |x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla| {
                    let b = Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)));
                    window.paint_quad(quad(b, px(0.), color, px(0.), gpui::transparent_black(), Default::default()));
                };
                let (l, t, rt, bm) = (r.left().as_f32(), r.top().as_f32(), r.right().as_f32(), r.bottom().as_f32());
                let (w, h) = (rt - l, bm - t);
                if dragging {
                    let line = white.opacity(0.5);
                    for f in [1.0 / 3.0, 2.0 / 3.0] {
                        fill(l + w * f - 0.5, t, l + w * f + 0.5, bm, line);
                        fill(l, t + h * f - 0.5, rt, t + h * f + 0.5, line);
                    }
                }
                let edge = white.opacity(0.9);
                fill(l, t - 1.0, rt, t, edge);
                fill(l, bm, rt, bm + 1.0, edge);
                fill(l - 1.0, t, l, bm, edge);
                fill(rt, t, rt + 1.0, bm, edge);
                // Handles just outside the frame, so they never hide the image.
                const LEN: f32 = 20.0;
                const THICK: f32 = 3.0;
                let (lx, ly) = (LEN.min(w / 2.0), LEN.min(h / 2.0));
                fill(l - THICK, t - THICK, l + lx, t, white);
                fill(l - THICK, t, l, t + ly, white);
                fill(rt - lx, t - THICK, rt + THICK, t, white);
                fill(rt, t, rt + THICK, t + ly, white);
                fill(l - THICK, bm, l + lx, bm + THICK, white);
                fill(l - THICK, bm - ly, l, bm, white);
                fill(rt - lx, bm, rt + THICK, bm + THICK, white);
                fill(rt, bm - ly, rt + THICK, bm, white);
                let (mx, my) = (l + w / 2.0, t + h / 2.0);
                if w > LEN * 3.0 {
                    fill(mx - LEN / 2.0, t - THICK, mx + LEN / 2.0, t, white);
                    fill(mx - LEN / 2.0, bm, mx + LEN / 2.0, bm + THICK, white);
                }
                if h > LEN * 3.0 {
                    fill(l - THICK, my - LEN / 2.0, l, my + LEN / 2.0, white);
                    fill(rt, my - LEN / 2.0, rt + THICK, my + LEN / 2.0, white);
                }
            });
        }

        if self.first_frame_exit {
            self.first_frame_exit = false;
            cx.defer(|cx| cx.quit());
        }
    }

    pub fn has_image(&self) -> bool {
        self.img.is_some()
    }

    /// Output size after crop and orientation.
    pub fn output_size(&self) -> Option<(u32, u32)> {
        let img = self.img.as_ref()?;
        Some(match self.doc.state().crop {
            Some(c) => (c.w, c.h),
            None => img.size(self.doc.state().orient),
        })
    }

    pub fn file_name(&self) -> Option<SharedString> {
        self.img.as_ref()?.name.clone()
    }

    pub fn is_dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    pub fn crop_size(&self) -> Option<(u32, u32)> {
        self.crop_pending.map(|c| (c.w, c.h))
    }
}

/// Keep where the window is, for the next one (see `Editor::restore_window`).
fn remember_window(window: &Window) {
    if let Some(p) = ui::hwnd(window).and_then(pixust_win::window::placement) {
        pixust_win::settings::set_window_placement(&p);
    }
}

/// Windows paths: the same file in other letter case.
fn same_file(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) || a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Delete for good, read-only or not, as Explorer's Shift+Delete does.
fn remove_for_good(path: &Path) -> std::io::Result<()> {
    if let Ok(meta) = std::fs::metadata(path)
        && meta.permissions().readonly()
    {
        let mut p = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(path, p)?;
    }
    std::fs::remove_file(path)
}

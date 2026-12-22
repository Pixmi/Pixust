<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/pixust-logo-horizontal-dark.svg">
    <img src="assets/brand/pixust-logo-horizontal.svg" alt="Pixust" height="72">
  </picture>
</p>

<p align="center">
  <b>English</b> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a>
</p>

Pixust is a lightweight Windows app for taking screenshots, viewing images, marking them up and converting them, written in Rust. It does a few things and tries to do them quickly: press a key, pick an area, draw a box around what matters, and send it on.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/editor-dark.png">
    <img src="assets/screenshots/editor-light.png" alt="Pixust's editor: a sample report marked up with a rectangle, an arrow, an ellipse and a highlighter" width="868">
  </picture>
</p>

## Features

- **Screenshots.** A tiny tray app (about 1.6 MB of memory, no CPU while idle). Press `PrintScreen` or `Alt+Shift+S`, and the screen freezes: drag a region, click a window, or press `Space` for the whole monitor. The shot is copied to the clipboard and saved to `Pictures\Pixust` (or a folder you choose), and a notification opens it in the editor. HDR screens are captured in HDR and tone-mapped.
- **Viewing.** Zoom and pan smoothly, even on very large images, and step through the other images in the folder. Plays GIF and WebP animations, and turns photos upright from their EXIF orientation.
- **Editing.** Crop, rotate and flip, and mark up with a pencil, a highlighter, and shapes (line, rectangle, ellipse, arrow). A rough rectangle, circle, line or arrow drawn by hand snaps into a clean shape; one `Ctrl+Z` brings back the hand-drawn version. Marks stay editable: select, move or delete them, with full undo and redo. Nothing touches the original file until you save.
- **Converting.** Save one image, or a batch of files and folders, as PNG, JPEG, WebP (lossless or lossy) or BMP. Batch conversion never overwrites a file.
- **Formats.** Opens PNG, JPEG, WebP, GIF, BMP, TIFF, ICO, SVG/SVGZ, and through Windows' own codecs HEIC, HEIF, AVIF and JPEG XR.
- **Fits in.** A clean interface with light and dark themes that can follow Windows, in English, Traditional Chinese and Japanese. Pixust can list itself under "Open with" for image files, and can start when you sign in.

Requires Windows 10 or 11 (x64).

## Installing

With [winget](https://learn.microsoft.com/windows/package-manager/winget/):

```
winget install Pixmi.Pixust
```

Or download from [Releases](https://github.com/Pixmi/Pixust/releases/latest):

- `Pixust-<version>-setup-x64.exe`: installs for the current user into `%LOCALAPPDATA%\Pixust`, no administrator rights needed. Remove it under Windows Settings > Apps.
- `Pixust-<version>-portable-x64.zip`: unzip anywhere and run `pixust-daemon.exe`.

The files are not code-signed, so Windows SmartScreen may warn on the first run (More info > Run anyway).

## Building from source

### What you need

- **Rust**, the MSVC toolchain (`x86_64-pc-windows-msvc`), version 1.88 or newer; install it with [rustup](https://rustup.rs).
- **Visual Studio 2022 Build Tools** (or Visual Studio) with the *Desktop development with C++* workload, which includes the MSVC compiler and the Windows SDK. The build uses the SDK's `rc.exe` to embed icons and `fxc.exe` to compile GPUI's shaders.
- **PowerShell 7** (`pwsh`), only for the packaging script.

### Build and run

```powershell
git clone <this repository>
cd Pixust
cargo build --release

target\release\pixust-daemon.exe          # start the tray app
target\release\pixust.exe picture.png     # open an image in the editor
target\release\pixust.exe --settings      # open the settings page
cargo test --workspace                    # run the tests
```

Keep `pixust.exe` and `pixust-daemon.exe` in the same folder: each one starts the other (the tray app opens the editor, and the editor's capture button takes a screenshot through `pixust-daemon.exe --capture-once`).

### Packaging

```powershell
pwsh scripts\package.ps1
```

This builds a release and writes:

- `dist\Pixust\`: a portable folder; run `pixust-daemon.exe` in it.
- `dist\pixust-setup.exe`: a single-file installer.

The installer installs for the current user only, in `%LOCALAPPDATA%\Pixust`, with no administrator rights needed. It adds a Start menu shortcut and the "Open with" entries, and uninstalls from Windows Settings > Apps > Installed apps. For a silent install, run `pixust-setup.exe --quiet [--autostart]`. The installer is not code-signed, so Windows SmartScreen may warn before running it.

Releases are built by GitHub Actions when a version tag is pushed; [CHANGELOG.md](CHANGELOG.md) lists the steps.

To measure drawing performance, set `PIXUST_PERF=1` before starting the editor. Every 120 frames, or 500 ms after drawing stops, it writes canvas drawing times and render counts to `%TEMP%\pixust-perf.txt`.

## Using Pixust

### Taking a screenshot

| Input | Action |
|---|---|
| `PrintScreen` or `Alt+Shift+S` | Start a screenshot (the hotkey can be changed in Settings; a left click on the tray icon works too) |
| Drag | Select a region |
| Click | Select the window under the pointer |
| `Space` / `Enter` | Capture the whole monitor under the pointer |
| `Esc` / right click | Cancel |

Windows 11 gives `PrintScreen` to its own Snipping Tool by default. If Pixust finds that setting on its first start, a notification shows where to turn it off.

The tray icon's right-click menu opens the latest screenshot, an image, the screenshots folder, or Settings, and quits Pixust.

### Editor shortcuts

| Keys | Action |
|---|---|
| `Ctrl+N`, the capture button | New screenshot: the editor hides, and opens the shot when you are done (asks first if there are unsaved edits) |
| `Ctrl+O` | Open |
| `Ctrl+S` | Save over the original (asks first, by default); pasted images and formats that cannot be written go to Save as |
| `Ctrl+Shift+S` | Save as (other formats are in the toolbar's Save and convert menu) |
| `Ctrl+C` / `Ctrl+V` | Copy the edited image / paste an image, or open image files copied in File Explorer |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `Ctrl+,` | Settings |
| `←` / `→`, `Home` / `End` | Previous / next image, first / last image |
| `V` `P` `H` `S` `C` | Move and select, pencil, highlighter, shapes, crop |
| `Delete` | Delete the selected mark (also `Backspace`); with none selected, move the image to the Recycle Bin. `Esc` clears the selection |
| `Shift+Delete` | Delete the image permanently, after asking |
| `R` / `Shift+R`, `F` | Rotate right / left, flip horizontally |
| `Enter` / `Esc` | Apply / cancel a crop; `Esc` also closes menus and goes back to the move tool |
| Mouse wheel | Zoom around the pointer |
| Middle drag, `Space` + drag | Pan |
| `Ctrl+0`, `Ctrl+1`, `Ctrl+=` / `Ctrl+-` | Fit to window, actual size, zoom in / out |
| `Shift` while drawing a shape | Square, circle, 45° angles |

Clicking the pencil, highlighter or shapes button opens a menu of colors and widths. Each tool keeps its own, and its button shows the current color.

The crop tool starts with a frame around the whole image: drag its corners or edges to resize it, its inside to move it, or outside it to draw a new one.

Shape recognition can be turned off in Settings. Dropping several images or a folder on the window opens the batch conversion page; duplicate names get a number instead of overwriting.

### Settings

Open Settings with the gear button, `Ctrl+,`, or the tray menu. Settings are stored in `HKCU\Software\Pixust` and take effect at once, in the tray app too.

| Section | Options |
|---|---|
| Appearance | Theme (system, light, dark), language (English, 繁體中文, 日本語) |
| Screenshots | Use `PrintScreen`, custom hotkey, screenshots folder, start at sign-in |
| Editing | Turn drawings into shapes, ask before overwriting |
| Saving and converting | JPEG quality, lossless or lossy WebP, WebP quality |
| Files | List Pixust under "Open with", open Windows' default apps settings |
| Updates | Check for updates now or once a day |

Windows does not let apps make themselves the default, so that last step is yours, in Windows Settings.

Once a day the tray app asks GitHub whether a newer release is out. When one is, the editor's settings button gets a small `!` mark, and its tooltip names the new version; there is no notification. An installed Pixust then updates from Settings with one click: the installer is downloaded, checked against the release's `SHA256SUMS.txt`, whose signature must be Pixust's, and run quietly. A portable copy links to the download instead. Turn the daily check off under Settings > Updates.

### File formats

- **Opening.** PNG, JPEG, WebP, GIF, BMP, TIFF and ICO are decoded by Pixust itself. HEIC, HEIF, AVIF and JPEG XR use the codecs installed in Windows. HDR images are tone-mapped to standard range.
- **SVG.** SVG and SVGZ are drawn into pixels to be edited (small drawings at 1024 px on the longer side, at most 8192 px) and saved in a raster format. Files that an SVG refers to are never read; only images embedded in it are drawn.
- **Saving.** PNG, JPEG, WebP and BMP, 8 bits per channel: 16-bit images become 8-bit when saved.
- **Animations.** Editing and saving use the current frame, and batch conversion uses the first; `Ctrl+S` never writes over an animation.
- **Metadata.** The EXIF orientation is applied when opening. Saving keeps the ICC color profile and the camera data but drops the embedded thumbnail; a cropped or marked-up image loses all EXIF data, so that its preview cannot show what was cut out or covered.

## How it is built

| Crate | Contents |
|---|---|
| `pixust-core` | The markup model, coordinate mapping, rotation and cropping, the image pyramid, reading and writing files. No GUI. |
| `pixust-win` | Windows parts: clipboard, settings (registry), file associations, install and uninstall, WIC decoding for HEIC/AVIF/JPEG XR, HDR tone mapping. |
| `pixust-daemon` | The tray app, in plain Win32: tray icon, global hotkeys, the screen selection overlay, notifications. |
| `pixust` | The editor, viewer, batch conversion and settings, built with [GPUI](https://crates.io/crates/gpui). Started on demand, and ends when closed. |
| `pixust-setup` | The single-file installer, which carries the two programs above. Its window is the editor's own (`pixust --setup`, run from a temporary folder), with the system's task dialog as a fallback. |

Design notes:

- Marks are vectors in image pixel coordinates, so they stay sharp at any zoom. Undo and redo use small snapshots that share unchanged marks (`Arc`); the image itself is never modified.
- Rotating, flipping and cropping are non-destructive and applied when saving. The preview and the saved file use the same geometry (`pixust-core::geometry`), so they always match.
- Images are shown in tiles with a pyramid of smaller levels, because GPUI textures are limited to 16384 px and have no mipmaps (see `SPIKE.md`). A level's GPU tiles are made the first time it is needed, and rotating rebuilds only the level on screen.
- The selection overlay works on the captured bitmap directly: while dragging, it redraws only the area that changed (the XOR of the old and new rectangles), dimming it through a lookup table in 256-row bands, about 0.8 ms per move. HDR capture runs in a separate process, so the tray app stays small.
- The toolbar and status bar are cached views, redrawn only when their state changes; drawing and panning redraw only the canvas. A long pencil stroke being drawn is frozen into a path every 64 points.
- The title bar is drawn by Pixust (32 px high in both states, unlike the system one, which gets shorter when maximized); dragging, double clicks and Snap layouts are still Windows'. It is kept out of cached views, because GPUI drops window button hit areas when it reuses a cached view.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

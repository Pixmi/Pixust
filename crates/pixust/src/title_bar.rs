//! The window's title bar, drawn by us: the system's own is 8 px lower in a
//! maximized window than in a normal one. GPUI tells Windows what each part
//! is, so dragging, double click and snap layouts are still the system's. The
//! system menu is too, but a right click has to ask for it.

use std::{cell::RefCell, sync::Arc, sync::OnceLock};

use gpui::{
    App, Hsla, IntoElement, MouseButton, RenderImage, SharedString, Window, WindowControlArea, div, img, prelude::*, px, rgb,
};

use crate::{
    canvas::to_bgra,
    ui::{Theme, hwnd},
};

pub const HEIGHT: f32 = 32.0;
const BUTTON_WIDTH: f32 = 46.0;
const MARK: f32 = 16.0;

/// The PNG in an .ico file that is the smallest of at least `size` pixels.
fn ico_png(ico: &[u8], size: u32) -> Option<&[u8]> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(ico.get(i..i + 2)?.try_into().ok()?) as usize);
    let u32_at = |i: usize| Some(u32::from_le_bytes(ico.get(i..i + 4)?.try_into().ok()?) as usize);
    let entries = (0..u16_at(4)?).map(|i| 6 + 16 * i);
    // A width of 0 means 256.
    let width = |e: usize| ico.get(e).map(|&w| if w == 0 { 256 } else { w as u32 });
    let e = entries.filter(|&e| width(e).is_some_and(|w| w >= size)).min_by_key(|&e| width(e))?;
    let (len, at) = (u32_at(e + 8)?, u32_at(e + 12)?);
    ico.get(at..at.checked_add(len)?)
}

/// The app's mark, in the image drawn for this many pixels.
pub fn mark(size: u32) -> Option<Arc<RenderImage>> {
    thread_local! {
        static LAST: RefCell<Option<(u32, Arc<RenderImage>)>> = const { RefCell::new(None) };
    }
    LAST.with_borrow_mut(|last| {
        if last.as_ref().is_none_or(|(s, _)| *s != size) {
            let png = ico_png(include_bytes!("../../../assets/brand/pixust.ico"), size)?;
            let pixels = image::load_from_memory(png).ok()?.into_rgba8();
            *last = Some((size, Arc::new(RenderImage::new(vec![image::Frame::new(to_bgra(pixels))]))));
        }
        last.as_ref().map(|(_, i)| i.clone())
    })
}

/// The font with Windows' caption glyphs.
fn glyph_font(cx: &App) -> &'static str {
    static FONT: OnceLock<&'static str> = OnceLock::new();
    FONT.get_or_init(|| {
        let fluent = "Segoe Fluent Icons"; // Windows 11
        if cx.text_system().all_font_names().iter().any(|n| n == fluent) { fluent } else { "Segoe MDL2 Assets" }
    })
}

/// `resizable`: whether it has a maximize button.
pub fn title_bar(title: SharedString, t: Theme, window: &Window, cx: &App, resizable: bool) -> impl IntoElement + use<> {
    let color = if window.is_window_active() { t.fg } else { t.muted };
    let font = glyph_font(cx);
    let button = |id: &'static str, glyph: &'static str, area, hover: Hsla, on_hover: Hsla| {
        div()
            .id(id)
            .w(px(BUTTON_WIDTH))
            .h_full()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .font_family(font)
            .text_size(px(10.))
            .text_color(color)
            .hover(move |s| s.bg(hover).text_color(on_hover))
            .window_control_area(area)
            .child(glyph)
    };
    let max = if window.is_maximized() { "\u{e923}" } else { "\u{e922}" };
    let red = Hsla::from(rgb(0xC42B1C));
    div()
        .h(px(HEIGHT))
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .child(
            div()
                .id("title-drag")
                .flex_1()
                .min_w_0()
                .h_full()
                .pl_3()
                .flex()
                .items_center()
                .gap_2()
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_up(MouseButton::Right, |_, window, _| {
                    if let Some(h) = hwnd(window) {
                        pixust_win::window::show_system_menu(h);
                    }
                })
                .children(
                    mark((MARK * window.scale_factor()).round() as u32).map(|m| img(m).size(px(MARK)).flex_none()),
                )
                .child(div().flex_1().min_w_0().truncate().text_xs().text_color(color).child(title)),
        )
        .child(button("win-min", "\u{e921}", WindowControlArea::Min, t.active, t.fg))
        .when(resizable, |d| d.child(button("win-max", max, WindowControlArea::Max, t.active, t.fg)))
        .child(button("win-close", "\u{e8bb}", WindowControlArea::Close, red, gpui::white()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scale_has_its_own_mark() {
        let ico = include_bytes!("../../../assets/brand/pixust.ico");
        for (want, got) in [(16, 16), (20, 20), (24, 24), (28, 32), (32, 32), (40, 40), (48, 48), (200, 256)] {
            let png = ico_png(ico, want).expect("an image");
            assert_eq!(image::load_from_memory(png).unwrap().width(), got);
        }
        assert!(ico_png(ico, 300).is_none());
        assert!(ico_png(&ico[..20], 16).is_none());
    }
}

//! Questions asked over the editor, in its own look instead of the system's
//! task dialog: every `window.prompt` goes through here (see `build`).

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, PromptButton, PromptHandle, PromptLevel,
    PromptResponse, RenderablePromptHandle, SharedString, Window, div, prelude::*, px, rgb,
};

use crate::{
    settings_page::button,
    ui::{font, theme},
};

/// For `App::set_prompt_builder`.
pub fn build(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    actions: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let view = cx.new(|cx| Prompt {
        level,
        message: message.to_string().into(),
        detail: detail.map(|d| d.to_string().into()),
        actions: actions.to_vec(),
        focus: cx.focus_handle(),
    });
    handle.with_view(view, window, cx)
}

pub struct Prompt {
    level: PromptLevel,
    message: SharedString,
    detail: Option<SharedString>,
    actions: Vec<PromptButton>,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for Prompt {}

impl Focusable for Prompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Prompt {
    /// What Enter answers: the first button that is not Cancel.
    fn default_answer(&self) -> usize {
        self.actions.iter().position(|a| !a.is_cancel()).unwrap_or(0)
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "enter" => cx.emit(PromptResponse(self.default_answer())),
            "escape" => {
                if let Some(i) = self.actions.iter().position(PromptButton::is_cancel) {
                    cx.emit(PromptResponse(i));
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Prompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(window, cx);
        let main = self.default_answer();
        // Red for what cannot be undone.
        let (fill, on_fill): (Hsla, Hsla) = match self.level {
            PromptLevel::Critical => (rgb(0xC42B1C).into(), gpui::white()),
            _ => (t.accent, t.on_accent),
        };
        let answer = |i: usize, label: SharedString, cx: &mut Context<Self>| {
            button(gpui::ElementId::NamedInteger("prompt".into(), i as u64), label, true, t)
                .px_4()
                .when(i == main, |b| b.bg(fill).text_color(on_fill).hover(move |s| s.bg(fill.opacity(0.88))))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(i))))
        };
        // Cancel first, the answer that acts last, as on the other pages.
        let mut order: Vec<usize> = (0..self.actions.len()).collect();
        order.sort_by_key(|&i| !self.actions[i].is_cancel());
        let buttons: Vec<_> = order.into_iter().map(|i| answer(i, self.actions[i].label().clone(), cx)).collect();

        div()
            .id("prompt")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .absolute()
            .top_0()
            .left_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.35))
            // Nothing under it reacts while it is up.
            .occlude()
            .font_family(font(cx))
            .child(
                div()
                    .w(px(440.))
                    .max_w_full()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_lg()
                    .bg(t.panel)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    .child(div().text_lg().text_color(t.fg).child(self.message.clone()))
                    .children(self.detail.clone().map(|d| div().text_sm().text_color(t.muted).child(d)))
                    .child(div().mt_4().flex().justify_end().gap_2().children(buttons)),
            )
    }
}

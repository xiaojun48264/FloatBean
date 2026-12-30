//! Translation data never passes through the activity/status string.
use crate::theme;
use fb_core::SelectionLanguage;
use rune::{Color, El, OverlayHandle, TextEdit, TextStyle, Tx, col, el, row, text};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationInput {
    pub id: u64,
    pub text: String,
    pub target: SelectionLanguage,
}
pub struct TranslationReply {
    pub input: TranslationInput,
    pub output: Option<String>,
}
#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    pub edit: TextEdit,
    pub english: bool,
    pub pending: Option<TranslationInput>,
    pub reply: Option<TranslationReply>,
    pub message: &'static str,
    pub pin: Option<OverlayHandle<Pin>>,
    pub pinned: bool,
    pub pinned_from: Option<(fb_core::CaptureId, fb_core::Revision)>,
    pub close_pin: Option<Arc<dyn Fn() + Send + Sync>>,
    pub from_editor: Option<(fb_core::CaptureId, fb_core::Revision)>,
    next: u64,
}
impl Panel {
    pub fn target(&self) -> SelectionLanguage {
        if self.english {
            SelectionLanguage::English
        } else {
            SelectionLanguage::Chinese
        }
    }
    fn matches(&self, input: &TranslationInput) -> bool {
        self.edit.text == input.text && self.target() == input.target
    }
    pub fn output(&self) -> Option<&str> {
        self.reply
            .as_ref()
            .filter(|r| self.matches(&r.input))?
            .output
            .as_deref()
    }
    pub fn begin(&mut self) -> TranslationInput {
        self.next += 1;
        let request = TranslationInput {
            id: self.next,
            text: self.edit.text.clone(),
            target: self.target(),
        };
        self.pending = Some(request.clone());
        self.reply = None;
        self.message = "正在本地翻译";
        request
    }
    pub fn clear(&mut self) {
        self.pending = None;
        self.reply = None;
        self.edit = Default::default();
        self.open = false;
        self.from_editor = None;
        self.message = "";
    }
    pub fn invalidate_edit(&mut self) -> bool {
        if self.pending.as_ref().is_some_and(|i| !self.matches(i))
            || self.reply.as_ref().is_some_and(|r| !self.matches(&r.input))
        {
            self.pending = None;
            self.reply = None;
            self.message = "原文或方向已更改，请重新翻译";
            true
        } else {
            false
        }
    }
    pub fn receive(&mut self, r: TranslationReply) -> bool {
        if r.input.id == 0 {
            self.clear();
            self.edit.text = r.input.text.clone();
            self.english = r.input.target == SelectionLanguage::English;
        } else if self.pending.as_ref() != Some(&r.input) || !self.matches(&r.input) {
            return false;
        }
        self.pending = None;
        self.message = if r.output.is_some() {
            "翻译完成"
        } else {
            "未能翻译，可更正原文后重试"
        };
        self.reply = Some(r);
        true
    }
    pub fn unpin(&mut self) {
        self.pinned = false;
        self.pinned_from = None;
        if let Some(handle) = &self.pin {
            handle.hide();
            handle.update(|s, _| *s = Pin::default());
        }
    }
    pub fn pin_result(&mut self) {
        let Some(value) = self.output().map(str::to_owned) else {
            return;
        };
        self.pin_text(value, self.from_editor);
    }
    pub fn pin_text(
        &mut self,
        value: String,
        owner: Option<(fb_core::CaptureId, fb_core::Revision)>,
    ) {
        if let Some(handle) = &self.pin {
            let close = self.close_pin.clone();
            handle.update(move |s, _| {
                *s = Pin {
                    value,
                    close,
                    hovered: false,
                }
            });
            let was_pinned = self.pinned;
            self.pinned = true;
            self.pinned_from = owner;
            if !was_pinned {
                handle.set_placement(Some(theme::pin_safe_placement()));
            }
            handle.show();
        }
    }
}
#[derive(Default)]
pub(crate) struct Pin {
    value: String,
    close: Option<Arc<dyn Fn() + Send + Sync>>,
    hovered: bool,
}
impl Pin {
    pub(crate) fn preview(value: &str, hovered: bool) -> Self {
        Self {
            value: value.to_owned(),
            close: None,
            hovered,
        }
    }
}
pub(crate) fn pin_view(s: &Pin, _: &mut rune::Cx<Pin>) -> El {
    let actions_opacity = if s.hovered { 1.0 } else { 0.0 };
    col()
        .key("pin-surface")
        .w_full()
        .h_full()
        .radius(15.)
        .fill(theme::card_surface())
        .border(1., theme::card_border())
        .shadow(12., 30., Color::BLACK.alpha(0.22))
        .on_hover_change(|s: &mut Pin, inside: bool, _: &mut Tx| s.hovered = inside)
        .child(
            row()
                .w_full()
                .h(40.)
                .center_y()
                .border_sides([0., 0., 1., 0.], theme::card_divider())
                .child(
                    row()
                        .grow(1.)
                        .h_full()
                        .center_y()
                        .hit()
                        .window_drag_thresholded()
                        .child(el().w(14.))
                        .child(el().size(8., 8.).radius(4.).fill(theme::brand_primary()))
                        .child(el().w(8.))
                        .child(theme::label(
                            "浮豆 · 钉住译文",
                            12.5,
                            650.,
                            theme::card_ink_primary(),
                        )),
                )
                .child(
                    row()
                        .center_y()
                        .gap(6.)
                        .opacity(actions_opacity)
                        .child(
                            el().key("pin-copy")
                                .role("button")
                                .label("复制译文")
                                .size(54., 26.)
                                .radius(7.)
                                .center()
                                .fill(theme::brand_primary())
                                .hover_fill(theme::brand_primary_hover())
                                .hit()
                                .child(theme::label("复制", 12., 600., Color::WHITE))
                                .on_press(|s: &mut Pin, tx: &mut Tx| {
                                    if !s.value.is_empty() {
                                        tx.copy(s.value.clone());
                                    }
                                }),
                        )
                        .child(
                            el().key("pin-close")
                                .role("button")
                                .label("关闭")
                                .size(26., 26.)
                                .radius(7.)
                                .center()
                                .fill(Color::BLACK.alpha(0.05))
                                .hover_fill(Color::BLACK.alpha(0.10))
                                .hit()
                                .child(theme::stroke_icon(
                                    theme::ICON_CLOSE,
                                    theme::card_ink_muted(),
                                    13.5,
                                ))
                                .on_press(|s: &mut Pin, _: &mut Tx| {
                                    if let Some(close) = &s.close {
                                        close()
                                    }
                                }),
                        ),
                )
                .child(el().w(10.)),
        )
        .child(
            col()
                .w_full()
                .grow(1.)
                .padding(14.)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text(&s.value)
                        .font(TextStyle::new(14., 450.))
                        .w_full()
                        .wrap()
                        .color(theme::card_ink_primary()),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replies_require_current_text_direction_and_job() {
        let mut panel = Panel::default();
        panel.edit.text = "input".into();
        let old = panel.begin();
        panel.english = true;
        assert!(panel.invalidate_edit());
        let input = panel.begin();
        assert!(!panel.receive(TranslationReply {
            input: old,
            output: Some("旧结果".into())
        }));
        assert!(panel.receive(TranslationReply {
            input,
            output: Some("result".into())
        }));
        assert_eq!(panel.output(), Some("result"));
        panel.edit.text.push('!');
        assert!(panel.output().is_none());
        panel.invalidate_edit();
        panel.edit.text.pop();
        assert!(panel.output().is_none());
    }

    #[test]
    fn pin_view_reveals_actions_on_hover_inside_compact_bounds() {
        let state = Pin::preview("请求超时，请稍后重试。", false);
        let mut rt = rune::Runtime::new(
            state,
            pin_view,
            theme::PIN_WINDOW_SIZE,
            rune::Env::new(false, 2.),
        );
        rt.frame(0.);
        assert!(!rt.state.hovered);
        rt.pointer_move(120., 80.);
        rt.frame(0.016);
        assert!(rt.state.hovered);
        for key in ["pin-copy", "pin-close"] {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            assert!(
                x >= 0.
                    && y >= 0.
                    && x + w <= theme::PIN_WINDOW_SIZE.0
                    && y + h <= theme::PIN_WINDOW_SIZE.1,
                "{key}"
            );
        }
    }
}

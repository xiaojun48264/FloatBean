//! Translation data never passes through the activity/status string.
use fb_core::SelectionLanguage;
use rune::{El, OverlayHandle, TextEdit, Tx, col, el, row, text};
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
            handle.update(move |s, _| *s = Pin { value, close });
            let was_pinned = self.pinned;
            self.pinned = true;
            self.pinned_from = owner;
            if !was_pinned {
                handle.place(rune::ScreenEdge::Top, 88.);
            }
            handle.show();
        }
    }
}
#[derive(Default)]
pub(crate) struct Pin {
    value: String,
    close: Option<Arc<dyn Fn() + Send + Sync>>,
}
pub(crate) fn pin_view(s: &Pin, _: &mut rune::Cx<Pin>) -> El {
    col()
        .w_full()
        .h_full()
        .padding(16.)
        .gap(10.)
        .radius(14.)
        .fill(rune::Color::BLACK.alpha(0.97))
        .child(
            row()
                .gap(16.)
                .child(
                    el().w(152.)
                        .h(30.)
                        .hit()
                        .window_drag_thresholded()
                        .child(text("浮豆 · 离线译文").color(rune::Color::WHITE)),
                )
                .child(
                    el().key("pin-copy")
                        .w(84.)
                        .h(30.)
                        .hit()
                        .child(text("复制译文").color(rune::Color::WHITE))
                        .on_press(|s: &mut Pin, tx: &mut Tx| {
                            if !s.value.is_empty() {
                                tx.copy(s.value.clone());
                            }
                        }),
                )
                .child(
                    el().key("pin-close")
                        .w(64.)
                        .h(30.)
                        .hit()
                        .child(text("关闭").color(rune::Color::WHITE))
                        .on_press(|s: &mut Pin, _: &mut Tx| {
                            if let Some(close) = &s.close {
                                close()
                            }
                        }),
                ),
        )
        .child(
            col()
                .w_full()
                .h(154.)
                .scroll(rune::ScrollSpec::default())
                .child(text(&s.value).w_full().wrap().color(rune::Color::WHITE)),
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
}

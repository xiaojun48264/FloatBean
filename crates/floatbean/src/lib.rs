//! Public startup contract for the desktop process.

mod capture;
mod desktop;
#[cfg(windows)]
mod desktop_preferences;
mod editor;
mod language;
mod monitor;
mod update;

use std::sync::{Arc, atomic::AtomicBool};

pub use capture::{CaptureBackendStatus, CaptureRuntime, RuntimeCaptureReceipt};
#[cfg(test)]
pub use capture::{MemoryOcrProvider, OcrProvider};
pub use desktop::run;
pub use fb_ui::{
    CleanupAdapter, DesktopDispatch, DesktopSurface, DesktopSurfaceBridge, EditorCommand,
    EditorSnapshot, EditorTool, EscapeOutcome, FocusLayer, HotkeyError, HotkeyManager,
    InstanceLease, InstanceStart, MemoryCleanupAdapter, MemoryInstanceBroker,
    MemoryShortcutRegistry, MemoryTray, PreviewAnnotation, ShellAction, ShellLifecycle, ShellState,
    Shortcut, ShortcutAction, ShortcutBindings, ShortcutModifiers, ShortcutParseError,
    ShortcutRegistrar, TrayAction, TrayAdapter,
};
pub use language::{RuntimeLanguageBridge, RuntimeTranslationDispatcher, SelectionRuntime};

use capture::{RuntimeCaptureFrames, capture_error_message};
use fb_core::{
    CaptureId, CoreIdentity, Revision, SelectionAction, SelectionCompletion, SelectionFallback,
    SelectionFallbackReason, SelectionLanguage, SelectionTranslationRequest, Ticket,
};
use fb_image::{CaptureError, EditorSession, FrameStatus};
use fb_language::{
    Language as ProcessLanguage,
    client::{Job, Outcome},
};
use fb_win::WindowsSelectionAutomation;
#[cfg(not(test))]
use language::process_language;
use language::route;

pub struct Runtime {
    pub identity: CoreIdentity,
    pub protocol_version: u16,
    pub(crate) selection: SelectionRuntime,
    pub(crate) language: RuntimeLanguageBridge,
    pub(crate) capture: CaptureRuntime,
    pub(crate) capture_translation_ticket: Option<(Ticket, CaptureId, Revision, bool)>,
}

pub(crate) enum RuntimeCommand {
    Translate(Option<fb_ui::TranslationInput>),
    StickerExport(fb_ui::StickerExport),
    Shell(ShellAction, u64, Option<fb_win::SelectionFocus>),
    Editor {
        request: u64,
        command: EditorCommand,
        capture: CaptureId,
        revision: Revision,
        valid: Arc<AtomicBool>,
    },
}

pub(crate) enum RuntimeLanguageEvent {
    Panel(fb_ui::TranslationReply),
    Status(String),
    Selection(SelectionCompletion),
    CaptureTranslation { text: String, revision: Revision },
}

impl Runtime {
    pub fn selection_mut(&mut self) -> &mut SelectionRuntime {
        &mut self.selection
    }

    pub fn capture_runtime(&self) -> &CaptureRuntime {
        &self.capture
    }

    pub fn handle_shortcut(
        &mut self,
        action: ShortcutAction,
        ticket: Ticket,
    ) -> Option<SelectionAction> {
        self.guarded_shortcut(action, ticket, || true)
    }

    pub(crate) fn guarded_shortcut(
        &mut self,
        action: ShortcutAction,
        ticket: Ticket,
        mut still_focused: impl FnMut() -> bool,
    ) -> Option<SelectionAction> {
        let changed = || {
            Some(SelectionAction::Fallback {
                ticket,
                reason: SelectionFallbackReason::FocusChanged,
                fallback: SelectionFallback::ManualPasteOrRegion,
                activity: "焦点已变化，请重新划词或手动输入",
                preserve_clipboard: true,
            })
        };
        if action == ShortcutAction::TranslateSelection {
            self.cancel_panel();
            if !still_focused() {
                return changed();
            }
        }
        let result = self.selection.handle_shortcut(action, ticket);
        if action == ShortcutAction::TranslateSelection && !still_focused() {
            self.selection.take_pending_requests();
            self.selection.invalidate(ticket);
            return changed();
        }
        let mut submit_failure = None;
        for request in self.selection.take_pending_requests() {
            self.language.panel = Some((
                request.ticket,
                fb_ui::TranslationInput {
                    id: 0,
                    text: request.text.clone(),
                    target: request.target,
                },
            ));
            if self.language.submit(request.clone()).is_err() {
                self.language.panel = None;
                submit_failure = Some(request.ticket);
                break;
            }
        }
        if let Some(ticket) = submit_failure {
            self.selection.invalidate(ticket);
            return Some(SelectionAction::Fallback {
                ticket,
                reason: SelectionFallbackReason::Unavailable,
                fallback: SelectionFallback::ManualPasteOrRegion,
                activity: "翻译任务不可用，请手动输入或框选",
                preserve_clipboard: true,
            });
        }
        result
    }

    pub(crate) fn cancel_panel(&mut self) {
        if let Some((ticket, _)) = self.language.panel.take() {
            self.selection.invalidate(ticket);
            self.language.cancel(ticket);
        }
    }
    pub(crate) fn handle_capture_action(&mut self, action: ShellAction, ticket: Ticket) -> String {
        let revision = Revision::new(ticket.revision);
        // Retry a failed startup only on an explicit capture command. The memory
        // placeholder remains unreachable when no real backend can be acquired.
        #[cfg(windows)]
        if matches!(
            self.capture.backend_status,
            CaptureBackendStatus::WindowsFallback(_)
        ) {
            let source = match fb_win::WindowsCapture::new() {
                Ok(source) => source,
                Err(error) => {
                    return capture_error_message(match error {
                        fb_win::CaptureInitError::AccessDenied => {
                            CaptureError::FrameRejected(fb_image::FrameRejection::ProtectedContent)
                        }
                        fb_win::CaptureInitError::NoOutputs => CaptureError::DisplayUnavailable,
                        _ => CaptureError::CaptureUnavailable,
                    })
                    .into();
                }
            };
            self.capture.topology =
                source.topology(self.capture.topology.generation.saturating_add(1));
            self.capture.frames = RuntimeCaptureFrames::Windows(source);
            self.capture.backend_status = CaptureBackendStatus::WindowsDxgi;
        }
        if let Err(error) = self.capture.begin_capture(revision, true) {
            return capture_error_message(error).into();
        }
        if let Some(frame) = &self.capture.frozen_frame {
            self.capture.capture_intent = if action == ShellAction::CaptureTranslation {
                self.capture.translate_after_selection = Some(ticket);
                fb_ui::CaptureIntent::Translate
            } else {
                fb_ui::CaptureIntent::Screenshot
            };
            if frame.status == FrameStatus::ProtectedContent {
                return "部分内容已由系统遮蔽，请拖动框选需要的区域".into();
            }
            return "请拖动框选需要的区域".into();
        }
        match action {
            ShellAction::CaptureRegion => "截图已捕获，可编辑".to_owned(),
            ShellAction::CaptureTranslation => self.extract_text(true),
            _ => String::new(),
        }
    }
    pub(crate) fn close_language(&mut self) {
        self.cancel_pending_capture();
        let had_overlay = !self.capture.overlay_blocks.is_empty();
        let attached = self.capture.attach_language;
        self.capture.purge_language_caches();
        self.capture.show_translation_overlay = true;
        if let Some(editor) = self.capture.editor_mut() {
            editor.clear_language_result();
            if attached || had_overlay {
                editor.output_options_changed();
                let revision = editor.revision();
                if let Some(mut composite) = self.capture.last_composite.take() {
                    composite.zeroize();
                }
                let _ = self.capture.rebuild_composite(revision);
                self.capture.submit = Some(fb_image::SubmissionProtocol::new(revision));
            }
        }
    }
    pub(crate) fn cancel_pending_capture(&mut self) {
        if let Some((ticket, ..)) = self.capture_translation_ticket.take() {
            self.language.cancel(ticket);
        }
        self.capture.pending_block_translations.clear();
        self.capture.active_block_index = None;
    }
    pub(crate) fn extract_text(&mut self, translate: bool) -> String {
        if self.capture.attach_language {
            return "请先移除附文，再重新识别".into();
        }
        self.close_language();
        let Some(editor) = self.capture.editor() else {
            return "请先框选".into();
        };
        let revision = editor.language_revision();
        let capture = self.capture.active_capture.unwrap();
        let Ok(crop) = editor.masked_crop() else {
            return "选区不可用".into();
        };
        self.language.sequence += 1;
        let ticket = Ticket::new(
            1,
            capture.value(),
            revision.value(),
            (1 << 63) | self.language.sequence,
        );
        self.capture_translation_ticket = Some((ticket, capture, revision, translate));
        #[cfg(test)]
        if self.capture.backend_status == CaptureBackendStatus::OfflineMemory {
            let value = MemoryOcrProvider.recognize(&crop).unwrap_or_default();
            if translate && !value.is_empty() {
                let extent = crop.extent();
                let lines = vec![fb_language::OcrLine {
                    x: 0,
                    y: 0,
                    width: extent.width,
                    height: extent.height,
                    text: value,
                }];
                return self.start_block_translations(capture, revision, lines, None);
            }
            self.language
                .fixtures
                .push_back((ticket, Outcome::Recognized(value)));
            return "正在本地识别".into();
        }
        let size = crop.extent();
        let job = if translate {
            Job::ocr_layout(route(ticket), size.width, size.height, crop.rgba8())
        } else {
            Job::ocr(route(ticket), size.width, size.height, crop.rgba8())
        };
        if job.is_err() {
            self.capture_translation_ticket = None;
            return "选区过大，请缩小范围后重试".into();
        }
        if self.language.submit_job(job).is_err() {
            self.capture_translation_ticket = None;
            return "无法启动本地语言服务，可重试或继续编辑".into();
        }
        "正在本地识别".into()
    }
    pub(crate) fn start_block_translations(
        &mut self,
        capture: CaptureId,
        revision: Revision,
        lines: Vec<fb_language::OcrLine>,
        forced_target: Option<SelectionLanguage>,
    ) -> String {
        let Some(editor) = self.capture.editor() else {
            self.capture_translation_ticket = None;
            return "选区不可用".into();
        };
        if editor.language_revision() != revision {
            self.capture_translation_ticket = None;
            return "截图已更改，旧识别已丢弃".into();
        }
        let Ok(crop) = editor.masked_crop() else {
            self.capture_translation_ticket = None;
            return "选区不可用".into();
        };
        let raw_lines = lines
            .into_iter()
            .map(|l| (fb_core::RectPx::new(l.x, l.y, l.width, l.height), l.text))
            .collect();
        let blocks = fb_image::prepare_text_blocks(raw_lines, crop.rgba8(), crop.extent());
        if blocks.is_empty() {
            self.capture_translation_ticket = None;
            return "未识别到文字，可重新框选".into();
        }
        let combined = blocks
            .iter()
            .map(|b| b.source.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let (default_source, default_target) = match forced_target {
            Some(SelectionLanguage::Chinese) => {
                (SelectionLanguage::English, SelectionLanguage::Chinese)
            }
            Some(SelectionLanguage::English) => {
                (SelectionLanguage::Chinese, SelectionLanguage::English)
            }
            _ => match fb_language::detect_language(&combined) {
                Some(ProcessLanguage::Chinese) => {
                    (SelectionLanguage::Chinese, SelectionLanguage::English)
                }
                Some(ProcessLanguage::English) => {
                    (SelectionLanguage::English, SelectionLanguage::Chinese)
                }
                _ => {
                    self.capture.original = Some((revision, combined));
                    self.capture_translation_ticket = None;
                    return "已提取原文，未识别到中英文".into();
                }
            },
        };
        self.capture.original = Some((revision, combined));
        self.capture.original_target = default_target;
        self.capture.overlay_blocks = blocks;
        self.capture.show_translation_overlay = true;
        self.capture.pending_block_translations.clear();
        self.capture.active_block_index = None;
        #[cfg(not(test))]
        if !self
            .language
            .client
            .as_ref()
            .is_some_and(|client| client.supports_target(process_language(default_target)))
        {
            self.capture.overlay_blocks.clear();
            self.capture_translation_ticket = None;
            return "已提取原文，离线翻译资源不可用".into();
        }
        for (idx, block) in self.capture.overlay_blocks.iter().enumerate() {
            let block_source = match fb_language::detect_language(&block.source) {
                Some(ProcessLanguage::Chinese) if default_target == SelectionLanguage::English => {
                    SelectionLanguage::Chinese
                }
                Some(ProcessLanguage::English) if default_target == SelectionLanguage::Chinese => {
                    SelectionLanguage::English
                }
                _ => default_source,
            };
            self.capture
                .pending_block_translations
                .push_back((idx, block_source, default_target));
        }
        self.dispatch_next_block_translation(capture, revision)
    }
    pub(crate) fn dispatch_next_block_translation(
        &mut self,
        capture: CaptureId,
        revision: Revision,
    ) -> String {
        while let Some((idx, source, target)) = self.capture.pending_block_translations.pop_front()
        {
            let Some(text) = self
                .capture
                .overlay_blocks
                .get(idx)
                .map(|b| b.source.clone())
            else {
                continue;
            };
            self.language.sequence += 1;
            let ticket = Ticket::new(
                1,
                capture.value(),
                revision.value(),
                (1 << 63) | self.language.sequence,
            );
            self.capture.active_block_index = Some(idx);
            self.capture_translation_ticket = Some((ticket, capture, revision, false));
            if self
                .language
                .submit(SelectionTranslationRequest {
                    ticket,
                    source,
                    target,
                    text,
                })
                .is_err()
            {
                self.capture.active_block_index = None;
                self.capture.pending_block_translations.clear();
                self.capture_translation_ticket = None;
                return "已保留原文，翻译暂不可用".into();
            }
            return "截图已捕获，正在翻译".into();
        }
        self.capture.active_block_index = None;
        self.capture_translation_ticket = None;
        "截图翻译完成".into()
    }
    pub(crate) fn flip_translation_target(&mut self) -> String {
        let Some(capture) = self.capture.active_capture else {
            return "编辑器未打开".into();
        };
        let Some(editor) = self.capture.editor() else {
            return "请先框选".into();
        };
        let revision = editor.language_revision();
        let next_target = match self.capture.original_target {
            SelectionLanguage::Chinese => SelectionLanguage::English,
            _ => SelectionLanguage::Chinese,
        };
        let next_source = match next_target {
            SelectionLanguage::Chinese => SelectionLanguage::English,
            _ => SelectionLanguage::Chinese,
        };
        self.cancel_pending_capture();
        self.capture.original_target = next_target;
        if !self.capture.overlay_blocks.is_empty() {
            for block in &mut self.capture.overlay_blocks {
                block.translation = None;
            }
            if let Some(editor) = self.capture.editor_mut() {
                editor.clear_language_result();
                editor.output_options_changed();
                let next_rev = editor.revision();
                let _ = self.capture.rebuild_composite(next_rev);
                self.capture.submit = Some(fb_image::SubmissionProtocol::new(next_rev));
            }
            for idx in 0..self.capture.overlay_blocks.len() {
                self.capture
                    .pending_block_translations
                    .push_back((idx, next_source, next_target));
            }
            return self.dispatch_next_block_translation(capture, revision);
        }
        if let Some((orig_rev, text)) = self.capture.original.clone()
            && orig_rev == revision
            && !text.trim().is_empty()
        {
            self.language.sequence += 1;
            let ticket = Ticket::new(
                1,
                capture.value(),
                revision.value(),
                (1 << 63) | self.language.sequence,
            );
            self.capture_translation_ticket = Some((ticket, capture, revision, false));
            if self
                .language
                .submit(SelectionTranslationRequest {
                    ticket,
                    source: next_source,
                    target: next_target,
                    text,
                })
                .is_err()
            {
                self.capture_translation_ticket = None;
                return "已保留原文，翻译暂不可用".into();
            }
            return "正在切换方向重新翻译".into();
        }
        "请先提取或翻译文字".into()
    }
    pub(crate) fn translate_original(
        &mut self,
        ticket: Ticket,
        capture: CaptureId,
        revision: Revision,
        text: String,
    ) -> String {
        self.capture.original = Some((revision, text.clone()));
        let (source, target) = match fb_language::detect_language(&text) {
            Some(ProcessLanguage::Chinese) => {
                (SelectionLanguage::Chinese, SelectionLanguage::English)
            }
            Some(ProcessLanguage::English) => {
                (SelectionLanguage::English, SelectionLanguage::Chinese)
            }
            _ => {
                self.capture_translation_ticket = None;
                return "已提取原文，未识别到中英文".into();
            }
        };
        self.capture.original_target = target;
        #[cfg(not(test))]
        if !self
            .language
            .client
            .as_ref()
            .is_some_and(|client| client.supports_target(process_language(target)))
        {
            self.capture_translation_ticket = None;
            return "已提取原文，离线翻译资源不可用".into();
        }
        // Translation has its own job, so a duplicate OCR response can never complete it.
        self.language.sequence += 1;
        let ticket = Ticket::new(
            ticket.epoch,
            ticket.session,
            ticket.revision,
            (1 << 63) | self.language.sequence,
        );
        self.capture_translation_ticket = Some((ticket, capture, revision, false));
        if self
            .language
            .submit(SelectionTranslationRequest {
                ticket,
                source,
                target,
                text,
            })
            .is_err()
        {
            self.capture_translation_ticket = None;
            return "已保留原文，翻译暂不可用".into();
        }
        "截图已捕获，正在翻译".into()
    }

    pub fn poll_language(&mut self) -> Vec<SelectionCompletion> {
        self.poll_language_events()
            .into_iter()
            .filter_map(|event| match event {
                RuntimeLanguageEvent::Selection(c) => Some(c),
                _ => None,
            })
            .collect()
    }
    pub(crate) fn poll_language_events(&mut self) -> Vec<RuntimeLanguageEvent> {
        if let Some((_, capture, revision, _)) = self.capture_translation_ticket
            && (self.capture.active_capture != Some(capture)
                || self.capture.editor().map(EditorSession::language_revision) != Some(revision))
        {
            self.cancel_pending_capture();
        }
        let mut events = Vec::new();
        while let Some((ticket, outcome)) = self.language.poll() {
            let Some((_, capture, revision, translate)) = self
                .capture_translation_ticket
                .filter(|(t, ..)| *t == ticket)
            else {
                if self
                    .language
                    .panel
                    .as_ref()
                    .is_some_and(|(t, _)| *t == ticket)
                {
                    let (_, input) = self.language.panel.take().unwrap();
                    let output = if let Outcome::Translated(text) = &outcome {
                        Some(text.clone())
                    } else {
                        None
                    };
                    let manual = input.id != 0;
                    if manual
                        || self.selection.controller.coordinator().active_ticket() == Some(ticket)
                    {
                        events.push(RuntimeLanguageEvent::Panel(fb_ui::TranslationReply {
                            input,
                            output,
                        }));
                    }
                    if manual {
                        continue;
                    }
                }
                if self.selection.controller.coordinator().active_ticket() != Some(ticket) {
                    continue;
                }
                if let Outcome::Translated(text) = outcome {
                    events.push(RuntimeLanguageEvent::Selection(
                        self.selection.complete(ticket, text),
                    ));
                } else {
                    self.selection.invalidate(ticket);
                    events.push(RuntimeLanguageEvent::Status("本地翻译不可用".into()));
                }
                continue;
            };
            self.capture_translation_ticket = None;
            let status = match outcome {
                Outcome::RecognizedLines(lines) => {
                    self.start_block_translations(capture, revision, lines, None)
                }
                Outcome::Recognized(text) if text.trim().is_empty() => {
                    "未识别到文字，可重新框选".into()
                }
                Outcome::Recognized(text) if translate => {
                    self.translate_original(ticket, capture, revision, text)
                }
                Outcome::Recognized(text) => {
                    self.capture.original_target = match fb_language::detect_language(&text) {
                        Some(ProcessLanguage::Chinese) => SelectionLanguage::English,
                        _ => SelectionLanguage::Chinese,
                    };
                    self.capture.original = Some((revision, text));
                    "已提取文字，可更正和复制".into()
                }
                Outcome::Translated(text) => {
                    if let Some(idx) = self.capture.active_block_index.take() {
                        if self.capture.editor().map(EditorSession::language_revision)
                            == Some(revision)
                            && let Some(block) = self.capture.overlay_blocks.get_mut(idx)
                        {
                            block.translation = Some(text);
                            if let Some(editor) = self.capture.editor_mut() {
                                editor.output_options_changed();
                                let next_rev = editor.revision();
                                let _ = self.capture.rebuild_composite(next_rev);
                                self.capture.submit =
                                    Some(fb_image::SubmissionProtocol::new(next_rev));
                            }
                            if !self.capture.pending_block_translations.is_empty() {
                                let status =
                                    self.dispatch_next_block_translation(capture, revision);
                                events.push(RuntimeLanguageEvent::Status(status));
                                continue;
                            }
                            let combined = self
                                .capture
                                .overlay_blocks
                                .iter()
                                .filter_map(|b| b.translation.as_deref())
                                .collect::<Vec<_>>()
                                .join("\n");
                            events.push(RuntimeLanguageEvent::CaptureTranslation {
                                text: combined,
                                revision,
                            });
                            continue;
                        }
                    } else {
                        events.push(RuntimeLanguageEvent::CaptureTranslation { text, revision });
                        continue;
                    }
                    "已忽略过期截图翻译结果".into()
                }
                Outcome::Timeout => "本地处理超时，可重试".into(),
                Outcome::Unavailable if self.capture.original.is_some() => {
                    "已保留原文，本地翻译不可用".into()
                }
                Outcome::Unavailable => "缺少本地识别引擎或语言包".into(),
                Outcome::Failed => "本地语言任务失败，可重试".into(),
            };
            events.push(RuntimeLanguageEvent::Status(status));
        }
        events
    }
    pub(crate) fn apply_capture_translation(&mut self, revision: Revision, text: &str) -> bool {
        let Some(editor) = self.capture.editor_mut() else {
            return false;
        };
        match editor.accept_language_result(revision, text.to_owned()) {
            Ok(()) => {
                self.capture.stale_translation_revision = None;
                true
            }
            Err(fb_image::EditError::StaleRevision { actual, .. }) => {
                self.capture.stale_translation_revision = Some(actual);
                false
            }
            Err(_) => false,
        }
    }

    pub fn set_resource_version(&mut self, version: impl Into<String>) {
        let version = version.into();
        if version.trim().is_empty() {
            return;
        }
        self.selection.invalidate_active();
        self.cancel_pending_capture();
        self.language.set_resource_version(version);
    }
}

/// Construct process state without reading a selection. Reading starts only after a shortcut.
pub fn startup() -> Runtime {
    #[cfg(windows)]
    {
        fb_image::install_glyph_rasterizer(fb_win::glyphs::rasterize);
        fb_image::install_sized_glyph_rasterizer(fb_win::glyphs::rasterize_sized);
        fb_image::install_annotation_rasterizer(fb_ui::rasterize_annotation);
    }
    let capture = {
        #[cfg(all(windows, not(test)))]
        {
            match CaptureRuntime::with_windows_capture() {
                Ok(runtime) => runtime,
                Err(error) => {
                    let mut runtime = CaptureRuntime::default();
                    runtime.backend_status = CaptureBackendStatus::WindowsFallback(error);
                    runtime
                }
            }
        }
        #[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
        {
            let mut runtime = CaptureRuntime::default();
            runtime.backend_status =
                CaptureBackendStatus::Native(fb_win::unix_capture::Backend::current());
            runtime
        }
        #[cfg(any(not(any(windows, target_os = "linux", target_os = "macos")), test))]
        {
            CaptureRuntime::default()
        }
    };
    Runtime {
        identity: CoreIdentity::current(),
        protocol_version: fb_wire::PROTOCOL_VERSION,
        selection: SelectionRuntime::new(WindowsSelectionAutomation::default()),
        language: RuntimeLanguageBridge::default(),
        capture,
        capture_translation_ticket: None,
    }
}

#[cfg(test)]
mod tests;

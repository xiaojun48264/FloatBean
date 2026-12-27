//! Rune-backed desktop shell.
//!
//! The shell owns the event loop, tray lifetime, global shortcut registrations, and the small
//! visible status window. Product code supplies a command handler so Rune remains isolated at the
//! UI boundary.

use rune::{
    App, AppHandle, AppSpec, Cx, El, Key, KeyEvent, OverlaySpec, Tray, TrayEvent, TrayIcon,
    TrayItem, TraySpec, Tx, col, text,
};
use std::fmt::Display;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, SyncSender},
};
use std::thread;
use std::time::Duration;

use fb_core::{DisplayInfo, IslandPlacement, MemoryPlacementStore, PlacementResolver, RectPx};

use crate::{
    EditorCommand, EditorSnapshot, EscapeOutcome, IslandOverlayState, IslandSurface,
    RuneEditorSurface, RuneIslandSurface, ShellAction, ShellState, ShortcutAction,
    editor_overlay_view, island_overlay_view,
};

const MAX_PENDING_ACTIONS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SingleInstanceOutcome {
    Primary,
    Forwarded,
}

fn single_instance_outcome(claimed: bool) -> SingleInstanceOutcome {
    if claimed {
        SingleInstanceOutcome::Primary
    } else {
        SingleInstanceOutcome::Forwarded
    }
}

/// Commands emitted by the desktop shell are handled by the product runtime.
pub trait DesktopCommandHandler: 'static {
    fn dispatch(&mut self, action: ShellAction) -> String;
    /// Dispatch plus an explicit commit bit.  UI mutations must happen only after the
    /// command was accepted by the runtime.  The default keeps existing handlers source
    /// compatible and treats their status as accepted.
    fn dispatch_with_effect(&mut self, action: ShellAction) -> DesktopDispatch {
        DesktopDispatch {
            status: self.dispatch(action),
            committed: true,
        }
    }
    fn poll(&mut self) -> Option<String>;
    /// Dispatch a command from the visible screenshot editor. Runtime handlers can translate
    /// these into `EditorSession` operations. The default keeps older handlers source-compatible.
    fn dispatch_editor(&mut self, command: EditorCommand) -> DesktopDispatch {
        DesktopDispatch {
            status: format!("编辑器命令未接入：{command:?}"),
            committed: false,
        }
    }
    /// Return the latest worker-owned editor snapshot. `None` means the offline handler has no
    /// frame yet. The UI retains its last snapshot in that case.
    fn editor_snapshot(&mut self) -> Option<EditorSnapshot> {
        None
    }
    fn set_waker(&mut self, _waker: DesktopWake) {}

    /// Return the worker-owned bridge used to marshal native surface changes onto Rune's UI
    /// thread. Production handlers opt in, while memory-only handlers keep the default path.
    fn capture_surface_bridge(&self) -> Option<DesktopSurfaceBridge> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopDispatch {
    pub status: String,
    pub committed: bool,
}

pub type DesktopWake = Arc<dyn Fn() + Send + Sync + 'static>;

/// The three Rune surfaces participating in secure display capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopSurface {
    MainWindow,
    Island,
    Editor,
}

/// A request sent by the capture worker and completed by the Rune UI thread.
pub struct DesktopSurfaceRequest {
    surface: DesktopSurface,
    visible: bool,
    reply: SyncSender<Result<(), String>>,
}

impl DesktopSurfaceRequest {
    pub fn surface(&self) -> DesktopSurface {
        self.surface
    }

    pub const fn visible(&self) -> bool {
        self.visible
    }

    pub fn respond(self, result: Result<(), String>) {
        let _ = self.reply.send(result);
    }
}

/// Thread-safe queue bridging the capture worker to Rune's UI thread. Rune handles are never
/// touched from the worker. Each request waits for an explicit UI-thread acknowledgement.
#[derive(Clone)]
pub struct DesktopSurfaceBridge {
    queue: Arc<Mutex<std::collections::VecDeque<DesktopSurfaceRequest>>>,
    wake: Arc<Mutex<Option<DesktopWake>>>,
}

impl std::fmt::Debug for DesktopSurfaceBridge {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DesktopSurfaceBridge")
            .field(
                "queued",
                &self.queue.lock().map(|queue| queue.len()).unwrap_or(0),
            )
            .finish()
    }
}

impl DesktopSurfaceBridge {
    pub fn new() -> Self {
        Self {
            queue: Arc::new(Mutex::new(std::collections::VecDeque::new())),
            wake: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_waker(&self, waker: DesktopWake) {
        *self.wake.lock().expect("surface bridge wake lock poisoned") = Some(waker);
    }

    pub fn request(&self, surface: DesktopSurface, visible: bool) -> Result<(), String> {
        let (reply, response) = mpsc::sync_channel(0);
        self.queue
            .lock()
            .expect("surface bridge queue lock poisoned")
            .push_back(DesktopSurfaceRequest {
                surface,
                visible,
                reply,
            });
        if let Some(waker) = self
            .wake
            .lock()
            .expect("surface bridge wake lock poisoned")
            .clone()
        {
            waker();
        }
        response
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| "Rune surface request timed out".to_owned())?
    }

    pub fn take_requests(&self) -> Vec<DesktopSurfaceRequest> {
        let mut queue = self
            .queue
            .lock()
            .expect("surface bridge queue lock poisoned");
        queue.drain(..).collect()
    }
}

impl Default for DesktopSurfaceBridge {
    fn default() -> Self {
        Self::new()
    }
}

/// Mutable Rune state. The product handler is deliberately kept behind this UI-owned state so
/// tray and shortcut callbacks always enqueue work on the Rune thread.
pub struct DesktopAppState<H: DesktopCommandHandler> {
    handler: H,
    pending: std::collections::VecDeque<ShellAction>,
    status: String,
    ticks: u64,
    shell: ShellState,
    island: Option<RuneIslandSurface>,
    editor: Option<RuneEditorSurface>,
    pending_editor_submission: Option<EditorCommand>,
    visible: bool,
    show_callback: Option<DesktopWake>,
    hide_callback: Option<DesktopWake>,
    surface_bridge: Option<DesktopSurfaceBridge>,
}

impl<H: DesktopCommandHandler> DesktopAppState<H> {
    pub fn new(handler: H) -> Self {
        Self {
            handler,
            pending: std::collections::VecDeque::new(),
            status: "浮豆已启动，等待快捷键或托盘命令".to_owned(),
            ticks: 0,
            shell: ShellState::default(),
            island: None,
            editor: None,
            pending_editor_submission: None,
            visible: true,
            show_callback: None,
            hide_callback: None,
            surface_bridge: None,
        }
    }

    /// Attach the single Rune island surface created by the desktop host.
    pub fn attach_island(&mut self, surface: RuneIslandSurface) {
        self.island = Some(surface);
    }

    pub fn island_visible(&self) -> bool {
        self.island
            .as_ref()
            .is_some_and(RuneIslandSurface::is_visible)
    }

    /// Attach the single Rune editor overlay created by the desktop host.
    pub fn attach_editor(&mut self, surface: RuneEditorSurface) {
        self.editor = Some(surface);
    }

    pub fn editor_visible(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(RuneEditorSurface::is_visible)
    }

    pub fn editor_snapshot(&self) -> Option<&EditorSnapshot> {
        self.editor.as_ref().map(RuneEditorSurface::snapshot)
    }

    pub fn enqueue(&mut self, action: ShellAction) -> bool {
        if self.pending.len() >= MAX_PENDING_ACTIONS {
            self.status = "操作繁忙，请稍后再试".to_owned();
            return false;
        }
        self.pending.push_back(action);
        true
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn tick_count(&self) -> u64 {
        self.ticks
    }

    pub fn set_waker(&mut self, waker: DesktopWake) {
        self.handler.set_waker(waker);
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// Install the native show operation while keeping visibility state testable without Rune.
    pub fn set_show_callback(&mut self, callback: DesktopWake) {
        self.show_callback = Some(callback);
    }

    pub fn set_hide_callback(&mut self, callback: DesktopWake) {
        self.hide_callback = Some(callback);
    }

    pub fn attach_surface_bridge(&mut self, bridge: DesktopSurfaceBridge) {
        self.surface_bridge = Some(bridge);
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Mark the app visible after an external AppHandle::show call.
    pub fn mark_visible(&mut self) {
        self.visible = true;
    }

    /// Hide the app and clear keyboard focus before returning Esc to the foreground app.
    pub fn hide(&mut self) {
        self.visible = false;
        self.shell.blur();
        if let Some(callback) = self.hide_callback.as_ref() {
            callback();
        }
    }

    /// Restore the app from a tray or shortcut command and request native visibility.
    pub fn restore(&mut self) {
        self.visible = true;
        self.shell.open_editor();
        if let Some(callback) = self.show_callback.as_ref() {
            callback();
        }
    }

    fn set_native_visibility(&mut self, visible: bool) {
        self.visible = visible;
        if visible {
            if let Some(callback) = self.show_callback.as_ref() {
                callback();
            }
        } else {
            self.shell.blur();
            if let Some(callback) = self.hide_callback.as_ref() {
                callback();
            }
        }
    }

    fn apply_surface_request(&mut self, request: DesktopSurfaceRequest) {
        let result = match request.surface() {
            DesktopSurface::MainWindow => {
                self.set_native_visibility(request.visible());
                Ok(())
            }
            DesktopSurface::Island => {
                if let Some(island) = self.island.as_mut() {
                    if request.visible() {
                        island.show();
                    } else {
                        island.hide();
                    }
                    Ok(())
                } else {
                    Err("Rune island surface is not attached".to_owned())
                }
            }
            DesktopSurface::Editor => {
                if let Some(editor) = self.editor.as_mut() {
                    if request.visible() {
                        editor.show();
                    } else {
                        editor.hide();
                    }
                    Ok(())
                } else {
                    Err("Rune editor surface is not attached".to_owned())
                }
            }
        };
        request.respond(result);
    }

    fn drain_surface_requests(&mut self) -> bool {
        let requests = self
            .surface_bridge
            .as_ref()
            .map(DesktopSurfaceBridge::take_requests)
            .unwrap_or_default();
        let changed = !requests.is_empty();
        for request in requests {
            self.apply_surface_request(request);
        }
        changed
    }

    /// Close only the editor surface. The desktop shell remains available, and Esc is never
    /// forwarded to hide the whole application from this path.
    pub fn close_editor(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.hide();
        }
        let dispatch = self.handler.dispatch_editor(EditorCommand::Cancel);
        self.status = dispatch.status;
    }

    pub fn show_editor(&mut self) {
        self.visible = true;
        self.shell.open_editor();
        if let Some(editor) = self.editor.as_mut() {
            editor.show();
        }
        if let Some(callback) = self.show_callback.as_ref() {
            callback();
        }
    }

    pub fn report_shortcut_error(&mut self, error: impl Display) {
        self.status = format!("快捷键不可用，请从托盘执行：{error}");
    }

    fn apply_status(&mut self, status: String) {
        self.status = status;
        if let Some(island) = self.island.as_mut() {
            if self.status.contains("正在") {
                island.set_activity(&self.status, None);
            } else {
                island.complete_activity(&self.status);
            }
        }
        if self.status.contains("截图已捕获") {
            if let Some(editor) = self.editor.as_mut() {
                editor.show();
            }
        }
        let submission_succeeded = self.status == "PNG 已保存"
            || self.status.starts_with("已复制 PNG")
            || self.status.starts_with("贴图已创建");
        if submission_succeeded && self.pending_editor_submission.is_some() {
            if let Some(editor) = self.editor.as_mut() {
                editor.hide();
            }
            self.shell.blur();
            self.pending_editor_submission = None;
        } else if self.status.contains("失败") {
            self.pending_editor_submission = None;
        }
    }

    fn drain_editor_commands(&mut self) -> bool {
        let commands = self
            .editor
            .as_ref()
            .map(RuneEditorSurface::take_commands)
            .unwrap_or_default();
        let mut changed = false;
        for command in commands {
            let pending_command = command.clone();
            let should_hide = matches!(
                command,
                EditorCommand::Cancel
                    | EditorCommand::SubmitPng
                    | EditorCommand::CopyPng
                    | EditorCommand::CreateSticker
            );
            let dispatch = self.handler.dispatch_editor(command);
            self.apply_status(dispatch.status);
            if dispatch.committed && should_hide {
                if let Some(editor) = self.editor.as_mut() {
                    editor.hide();
                }
                self.shell.blur();
            } else if should_hide && self.status.starts_with("正在更新") {
                // The worker has accepted the operation but has not committed the external
                // side effect. Keep the editor visible until a success status arrives.
                self.pending_editor_submission = Some(pending_command);
            }
            changed = true;
        }
        changed
    }

    fn sync_editor_snapshot(&mut self) -> bool {
        let Some(snapshot) = self.handler.editor_snapshot() else {
            return false;
        };
        if let Some(editor) = self.editor.as_mut() {
            editor.update_snapshot(snapshot);
            return true;
        }
        false
    }

    fn drain_commands(&mut self) -> bool {
        let mut changed = self.drain_surface_requests();
        changed |= self.drain_editor_commands();
        while let Some(action) = self.pending.pop_front() {
            let dispatch = self.handler.dispatch_with_effect(action);
            self.apply_status(dispatch.status);
            if dispatch.committed && action == ShellAction::ToggleIsland {
                if let Some(island) = self.island.as_mut() {
                    island.toggle();
                }
            }
            changed = true;
        }
        while let Some(status) = self.handler.poll() {
            self.apply_status(status);
            changed = true;
        }
        changed |= self.sync_editor_snapshot();
        changed
    }
}

fn desktop_view<H: DesktopCommandHandler>(
    state: &DesktopAppState<H>,
    _: &mut Cx<DesktopAppState<H>>,
) -> El {
    let action_button = |key: &'static str, label: &'static str, action: ShellAction| {
        rune::el()
            .key(key)
            .w_full()
            .h(34.0)
            .hit()
            .on_press(move |s: &mut DesktopAppState<H>, tx: &mut Tx| {
                s.restore();
                s.enqueue(action);
                tx.request_poll();
            })
            .child(text(label))
    };

    col()
        .w_full()
        .h_full()
        .padding(18.0)
        .gap(10.0)
        .child(text("浮豆").key("title"))
        .child(text(state.status()).key("status"))
        .child(action_button(
            "island",
            "切换灵动岛",
            ShellAction::ToggleIsland,
        ))
        .child(action_button(
            "capture",
            "取景截图",
            ShellAction::CaptureRegion,
        ))
        .child(action_button(
            "capture-translation",
            "截图并翻译",
            ShellAction::CaptureTranslation,
        ))
        .child(action_button(
            "translate-selection",
            "翻译当前选区",
            ShellAction::TranslateSelection,
        ))
        .child(
            rune::el()
                .key("open-editor")
                .w_full()
                .h(34.0)
                .hit()
                .on_press(|s: &mut DesktopAppState<H>, _tx: &mut Tx| s.show_editor())
                .child(text("打开截图编辑器")),
        )
        .child(text(format!("事件循环已运行 {} 次", state.tick_count())).key("ticks"))
}

fn on_action<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    tx: &mut Tx,
    action: ShellAction,
) {
    state.restore();
    state.enqueue(action);
    tx.request_poll();
}

fn on_capture_action<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    tx: &mut Tx,
    action: ShellAction,
) {
    // A capture trigger hides surfaces in the capture coordinator.  It must not reveal or
    // focus the shell before the frame has been accepted.
    state.enqueue(action);
    tx.request_poll();
}

fn on_toggle<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>, tx: &mut Tx) {
    // Toggling the passive island must not steal focus from the foreground app.
    state.enqueue(ShellAction::ToggleIsland);
    tx.request_poll();
}

fn on_capture<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>, tx: &mut Tx) {
    on_capture_action(state, tx, ShellAction::CaptureRegion);
}

fn on_capture_translation<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>, tx: &mut Tx) {
    on_capture_action(state, tx, ShellAction::CaptureTranslation);
}

fn on_translate_selection<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>, tx: &mut Tx) {
    on_action(state, tx, ShellAction::TranslateSelection);
}

fn desktop_poll<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    _: f64,
    _: &mut Tx,
) -> bool {
    state.ticks = state.ticks.saturating_add(1);
    state.drain_commands()
}

fn desktop_on_key<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if event.key != Key::Escape {
        return false;
    }
    match state.shell.on_escape() {
        EscapeOutcome::Handled(crate::FocusLayer::Editor) => {
            state.close_editor();
            tx.request_poll();
            true
        }
        EscapeOutcome::Handled(_) => true,
        EscapeOutcome::PassThrough => false,
    }
}

fn enqueue_tray_action<H: DesktopCommandHandler>(
    handle: &AppHandle<DesktopAppState<H>>,
    action: ShellAction,
) {
    let capture_trigger = matches!(
        action,
        ShellAction::CaptureRegion | ShellAction::CaptureTranslation
    );
    if !capture_trigger {
        handle.show();
    }
    handle.update(move |state, tx| {
        if !capture_trigger {
            state.mark_visible();
            state.shell.open_editor();
        }
        state.enqueue(action);
        tx.request_poll();
    });
}

fn tray_spec() -> TraySpec {
    let icon =
        TrayIcon::from_png_resized(include_bytes!("../../../assets/brand/FloatBean.png"), 16)
            .unwrap_or_else(|_| {
                let pixels = (0..16 * 16)
                    .flat_map(|_| [152_u8, 246_u8, 161_u8, 255_u8])
                    .collect();
                TrayIcon::rgba(16, 16, pixels)
            })
            .template(true);
    TraySpec::new("com.floatbean.desktop", "浮豆", icon)
        .tooltip("浮豆桌面助手")
        .menu(vec![
            TrayItem::Action {
                id: "toggle-island".to_owned(),
                label: "切换灵动岛".to_owned(),
                enabled: true,
            },
            TrayItem::Action {
                id: "translate-selection".to_owned(),
                label: "翻译当前选区".to_owned(),
                enabled: true,
            },
            TrayItem::Action {
                id: "capture-region".to_owned(),
                label: "取景截图".to_owned(),
                enabled: true,
            },
            TrayItem::Action {
                id: "capture-translation".to_owned(),
                label: "截图并翻译".to_owned(),
                enabled: true,
            },
            TrayItem::Action {
                id: "show".to_owned(),
                label: "打开浮豆窗口".to_owned(),
                enabled: true,
            },
            TrayItem::Action {
                id: "exit".to_owned(),
                label: "退出".to_owned(),
                enabled: true,
            },
        ])
}

/// Apply the same restore path used by tray and shortcut activation when Rune receives a
/// forwarded launch from its single-instance pipe. Keeping this in one function makes the
/// cross-process handoff observable at the shell seam without exposing Rune's callback ABI.
fn reopen_state<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>) {
    state.restore();
}

#[allow(dead_code)]
fn desktop_on_reopen<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    _has_visible_windows: bool,
    _tx: &mut Tx,
) -> bool {
    reopen_state(state);
    // Let Rune's platform default restore and focus the native window after the shell state has
    // recorded the activation. The callback's show request is idempotent with that default.
    false
}

/// Run the native Rune desktop shell until the user exits.
pub fn run_desktop<H: DesktopCommandHandler>(handler: H) -> Result<(), String> {
    // FloatBean has no deep-link or file-open command surface. Registering an empty allowlist
    // keeps arbitrary launch arguments from being interpreted as work while still allowing every
    // duplicate launch to use the single-instance reopen path.
    rune::url_schemes(std::iter::empty::<&str>());
    if matches!(
        single_instance_outcome(rune::single_instance("com.floatbean.desktop")),
        SingleInstanceOutcome::Forwarded
    ) {
        // Rune's Windows adapter forwards the launch over its per-user named pipe. Linux uses a
        // user-scoped socket and other targets keep their existing fallback semantics. The
        // primary process handles the forwarded launch on its UI thread via `on_reopen` below.
        return Ok(());
    }

    let capture_surface_bridge = handler.capture_surface_bridge();
    let mut spec = AppSpec::without_init("浮豆", (480.0, 320.0), desktop_view::<H>);
    spec.poll = Some(desktop_poll::<H>);
    spec.on_key = Some(desktop_on_key::<H>);
    // Keep Rune registrations in lockstep with the policy manager.  The native registrar is
    // supplied by the host build, while this fallback manager still records conflicts and the
    // persisted binding set used to construct Rune callbacks.
    let policy_manager = crate::HotkeyManager::new(crate::MemoryShortcutRegistry::new());
    for action in ShortcutAction::ALL {
        if let Some(error) = policy_manager.registration_error(action) {
            eprintln!("floatbean: shortcut policy rejected {action:?}: {error}");
        }
    }
    let bindings = policy_manager.bindings();
    let toggle_island = bindings
        .get(ShortcutAction::ToggleIsland)
        .expect("default island shortcut")
        .to_string();
    let capture_region = bindings
        .get(ShortcutAction::CaptureRegion)
        .expect("default capture shortcut")
        .to_string();
    let capture_translation = bindings
        .get(ShortcutAction::CaptureTranslation)
        .expect("default translation capture shortcut")
        .to_string();
    let translate_selection = bindings
        .get(ShortcutAction::TranslateSelection)
        .expect("default selection shortcut")
        .to_string();
    let mut app = App::new(spec)
        .on_reopen(desktop_on_reopen::<H>)
        .with_state(DesktopAppState::new(handler))
        .keep_running()
        .global_shortcut(toggle_island.as_str(), on_toggle::<H>)
        .global_shortcut(capture_region.as_str(), on_capture::<H>)
        .global_shortcut(capture_translation.as_str(), on_capture_translation::<H>)
        .global_shortcut(translate_selection.as_str(), on_translate_selection::<H>);
    let island_handle = app.overlay(
        OverlaySpec::new("floatbean-island", (460.0, 92.0), island_overlay_view).interactive(true),
        IslandOverlayState::default(),
    );
    let editor_handle = app.overlay(
        OverlaySpec::new("floatbean-editor", (900.0, 680.0), editor_overlay_view).interactive(true),
        EditorSnapshot::new(640, 480, fb_core::Revision::new(0)),
    );
    let handle = app.handle();
    handle.update(move |state, _| {
        let placement_store = MemoryPlacementStore::default();
        let mode = placement_store.load();
        let mut resolver = PlacementResolver::new(mode);
        resolver.update_topology(
            vec![DisplayInfo::new(
                1,
                RectPx::new(0, 0, 1920, 1080),
                100,
                true,
            )],
            Some(1),
        );
        let placement = resolver
            .placements()
            .first()
            .copied()
            .unwrap_or_else(|| IslandPlacement::new(1, RectPx::new(730, 0, 460, 92)));
        state.attach_island(RuneIslandSurface::new(island_handle, placement));
        state.attach_editor(RuneEditorSurface::new(
            editor_handle,
            EditorSnapshot::new(640, 480, fb_core::Revision::new(0)),
        ));
    });
    if let Some(bridge) = capture_surface_bridge {
        let bridge_wake_handle = handle.clone();
        handle.update(move |state, _| {
            bridge.set_waker(Arc::new(move || bridge_wake_handle.wake()));
            state.attach_surface_bridge(bridge);
        });
    }
    let wake_handle = handle.clone();
    let show_handle = handle.clone();
    let hide_handle = handle.clone();
    handle.update(move |state, _| {
        state.set_waker(Arc::new(move || wake_handle.wake()));
        state.set_show_callback(Arc::new(move || show_handle.show()));
        state.set_hide_callback(Arc::new(move || hide_handle.hide()));
    });
    let shortcut_monitor_stop = Arc::new(AtomicBool::new(false));
    let shortcut_monitor = {
        let stop = Arc::clone(&shortcut_monitor_stop);
        let monitor_handle = handle.clone();
        thread::Builder::new()
            .name("floatbean-shortcut-monitor".to_owned())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    for error in monitor_handle.take_shortcut_errors() {
                        monitor_handle.update(move |state, tx| {
                            state.report_shortcut_error(error);
                            tx.request_poll();
                        });
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            })
            .ok()
    };
    let tray = match Tray::new(tray_spec(), {
        let handle = handle.clone();
        move |event| match event {
            TrayEvent::Activate { token } => {
                if let Some(token) = token {
                    handle.activate(token);
                } else {
                    handle.show();
                }
            }
            TrayEvent::Menu(id) => match id.as_str() {
                "toggle-island" => enqueue_tray_action(&handle, ShellAction::ToggleIsland),
                "translate-selection" => {
                    enqueue_tray_action(&handle, ShellAction::TranslateSelection)
                }
                "capture-region" => enqueue_tray_action(&handle, ShellAction::CaptureRegion),
                "capture-translation" => {
                    enqueue_tray_action(&handle, ShellAction::CaptureTranslation)
                }
                "show" => {
                    handle.show();
                    handle.update(|state, _| state.mark_visible());
                }
                "exit" => handle.update(|_, tx| tx.quit()),
                _ => {}
            },
            _ => {}
        }
    }) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("floatbean: tray unavailable: {error}");
            None
        }
    };

    let result = app.try_run();
    shortcut_monitor_stop.store(true, Ordering::Relaxed);
    if let Some(monitor) = shortcut_monitor {
        let _ = monitor.join();
    }
    for error in handle.take_shortcut_errors() {
        eprintln!("floatbean: global shortcut unavailable: {error}");
    }
    drop(tray);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeHandler {
        actions: Vec<ShellAction>,
        editor_commands: Vec<EditorCommand>,
        polls: u32,
    }

    impl DesktopCommandHandler for FakeHandler {
        fn dispatch(&mut self, action: ShellAction) -> String {
            self.actions.push(action);
            format!("handled:{action:?}")
        }

        fn poll(&mut self) -> Option<String> {
            self.polls += 1;
            None
        }

        fn dispatch_editor(&mut self, command: EditorCommand) -> DesktopDispatch {
            self.editor_commands.push(command);
            DesktopDispatch {
                status: "编辑器已更新".to_owned(),
                committed: true,
            }
        }
    }

    #[test]
    fn shell_reduces_queued_actions_through_the_handler() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.enqueue(ShellAction::ToggleIsland);
        assert!(state.drain_commands());
        assert_eq!(state.status(), "handled:ToggleIsland");
        assert_eq!(state.handler.actions, [ShellAction::ToggleIsland]);
        assert_eq!(state.handler.polls, 1);
    }

    #[test]
    fn failed_dispatch_does_not_toggle_island_surface() {
        #[derive(Default)]
        struct Failing;
        impl DesktopCommandHandler for Failing {
            fn dispatch(&mut self, _action: ShellAction) -> String {
                "failed".to_owned()
            }
            fn dispatch_with_effect(&mut self, action: ShellAction) -> DesktopDispatch {
                DesktopDispatch {
                    status: self.dispatch(action),
                    committed: false,
                }
            }
            fn poll(&mut self) -> Option<String> {
                None
            }
        }
        let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
        let mut state = DesktopAppState::new(Failing);
        state.attach_island(RuneIslandSurface::new(
            handle,
            IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
        ));
        state.enqueue(ShellAction::ToggleIsland);
        state.drain_commands();
        assert!(!state.island_visible());
    }

    #[test]
    fn shell_view_contains_product_actions() {
        let state = DesktopAppState::new(FakeHandler::default());
        let mut runtime = rune::Runtime::new(
            state,
            desktop_view::<FakeHandler>,
            (480.0, 320.0),
            rune::Env::new(false, 1.0),
        );
        runtime.frame(0.0);
        assert!(runtime.find("translate-selection").is_some());
        assert!(runtime.find("capture-translation").is_some());
        assert!(runtime.find("open-editor").is_some());
    }

    #[test]
    fn editor_cancel_closes_only_editor_surface_and_dispatches_public_command() {
        let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.attach_editor(RuneEditorSurface::new(
            handle,
            EditorSnapshot::new(640, 480, fb_core::Revision::new(2)),
        ));
        state.show_editor();
        assert!(state.editor_visible());
        state.close_editor();
        assert!(!state.editor_visible());
        assert!(state.is_visible());
        assert_eq!(state.handler.editor_commands, [EditorCommand::Cancel]);
    }

    #[test]
    fn terminal_submission_stays_visible_until_worker_success() {
        #[derive(Default)]
        struct SubmitHandler {
            next_status: Option<String>,
        }
        impl DesktopCommandHandler for SubmitHandler {
            fn dispatch(&mut self, _action: ShellAction) -> String {
                String::new()
            }
            fn poll(&mut self) -> Option<String> {
                self.next_status.take()
            }
            fn dispatch_editor(&mut self, _command: EditorCommand) -> DesktopDispatch {
                DesktopDispatch {
                    status: "正在更新截图编辑器".to_owned(),
                    committed: false,
                }
            }
        }

        let (_, handle) = rune::OverlayHandle::<EditorSnapshot>::pending();
        let mut state = DesktopAppState::new(SubmitHandler::default());
        state.attach_editor(RuneEditorSurface::new(
            handle,
            EditorSnapshot::new(640, 480, fb_core::Revision::new(2)),
        ));
        state.show_editor();
        state
            .editor
            .as_ref()
            .unwrap()
            .snapshot()
            .queue_command(EditorCommand::SubmitPng);
        state.drain_commands();
        assert!(state.editor_visible());

        state.handler.next_status = Some("PNG 保存失败：Io(\"denied\")".to_owned());
        state.drain_commands();
        assert!(state.editor_visible());

        state.show_editor();
        state
            .editor
            .as_ref()
            .unwrap()
            .snapshot()
            .queue_command(EditorCommand::SubmitPng);
        state.drain_commands();
        state.handler.next_status = Some("PNG 已保存".to_owned());
        state.drain_commands();
        assert!(!state.editor_visible());
    }

    #[test]
    fn shell_applies_backpressure_to_pending_commands() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        assert!(state.enqueue(ShellAction::ToggleIsland));
        assert!(state.enqueue(ShellAction::CaptureRegion));
        assert!(!state.enqueue(ShellAction::CaptureTranslation));
        assert_eq!(state.status(), "操作繁忙，请稍后再试");
    }

    #[test]
    fn toggle_action_drives_the_attached_rune_island_surface() {
        let (_, handle) = rune::OverlayHandle::<IslandOverlayState>::pending();
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.attach_island(RuneIslandSurface::new(
            handle,
            IslandPlacement::new(1, RectPx::new(0, 0, 460, 92)),
        ));

        assert!(state.enqueue(ShellAction::ToggleIsland));
        assert!(state.drain_commands());
        assert!(state.island_visible());
        assert!(state.enqueue(ShellAction::ToggleIsland));
        assert!(state.drain_commands());
        assert!(!state.island_visible());
    }

    #[test]
    fn tray_restore_reveals_and_focuses_the_shell() {
        let shown = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let shown_counter = std::sync::Arc::clone(&shown);
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.set_show_callback(std::sync::Arc::new(move || {
            shown_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));

        state.hide();
        assert!(!state.is_visible());
        state.restore();

        assert!(state.is_visible());
        assert!(state.shell.has_focus());
        assert_eq!(shown.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn shortcut_failure_is_visible_and_preserves_tray_fallback_message() {
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.report_shortcut_error("Alt+Shift+T is already occupied");
        assert_eq!(
            state.status(),
            "快捷键不可用，请从托盘执行：Alt+Shift+T is already occupied"
        );
    }

    #[test]
    fn a_secondary_launch_is_forwarded_and_can_exit_successfully() {
        assert_eq!(
            single_instance_outcome(false),
            SingleInstanceOutcome::Forwarded
        );
        assert_eq!(
            single_instance_outcome(true),
            SingleInstanceOutcome::Primary
        );
    }

    #[test]
    fn instance_reopen_restores_shell_and_requests_native_visibility() {
        let shown = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let shown_counter = std::sync::Arc::clone(&shown);
        let mut state = DesktopAppState::new(FakeHandler::default());
        state.set_show_callback(std::sync::Arc::new(move || {
            shown_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        state.hide();

        reopen_state(&mut state);

        assert!(state.is_visible());
        assert!(state.shell.has_focus());
        assert_eq!(shown.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
    #[test]
    fn capture_surface_bridge_round_trips_worker_request_on_ui_thread() {
        let bridge = DesktopSurfaceBridge::new();
        let worker_bridge = bridge.clone();
        let worker = std::thread::spawn(move || {
            worker_bridge
                .request(DesktopSurface::Editor, false)
                .expect("UI should acknowledge editor hide");
        });
        let request = loop {
            if let Some(request) = bridge.take_requests().pop() {
                break request;
            }
            std::thread::yield_now();
        };
        assert_eq!(request.surface(), DesktopSurface::Editor);
        assert!(!request.visible());
        request.respond(Ok(()));
        worker
            .join()
            .expect("capture worker should receive acknowledgement");
    }
}

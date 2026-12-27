//! Rune-backed desktop shell.
//!
//! The shell owns the event loop, tray lifetime, global shortcut registrations, and the small
//! visible status window. Product code supplies a command handler so Rune remains isolated at the
//! UI boundary.

use rune::{
    App, AppHandle, AppSpec, Cx, El, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx, col, text,
};

use crate::ShellAction;

/// Commands emitted by the desktop shell are handled by the product runtime.
pub trait DesktopCommandHandler: 'static {
    fn dispatch(&mut self, action: ShellAction) -> String;
    fn poll(&mut self) -> Option<String>;
}

/// Mutable Rune state. The product handler is deliberately kept behind this UI-owned state so
/// tray and shortcut callbacks always enqueue work on the Rune thread.
pub struct DesktopAppState<H: DesktopCommandHandler> {
    handler: H,
    pending: Vec<ShellAction>,
    status: String,
    ticks: u64,
}

impl<H: DesktopCommandHandler> DesktopAppState<H> {
    pub fn new(handler: H) -> Self {
        Self {
            handler,
            pending: Vec::new(),
            status: "浮豆已启动，等待快捷键或托盘命令".to_owned(),
            ticks: 0,
        }
    }

    pub fn enqueue(&mut self, action: ShellAction) {
        self.pending.push(action);
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn tick_count(&self) -> u64 {
        self.ticks
    }

    fn drain_commands(&mut self) -> bool {
        let mut changed = false;
        for action in self.pending.drain(..) {
            self.status = self.handler.dispatch(action);
            changed = true;
        }
        if let Some(status) = self.handler.poll() {
            self.status = status;
            changed = true;
        }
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
        .child(text(format!("事件循环已运行 {} 次", state.tick_count())).key("ticks"))
}

fn on_action<H: DesktopCommandHandler>(
    state: &mut DesktopAppState<H>,
    tx: &mut Tx,
    action: ShellAction,
) {
    state.enqueue(action);
    tx.request_poll();
}

fn on_toggle<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>, tx: &mut Tx) {
    on_action(state, tx, ShellAction::ToggleIsland);
}

fn on_capture<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>, tx: &mut Tx) {
    on_action(state, tx, ShellAction::CaptureRegion);
}

fn on_capture_translation<H: DesktopCommandHandler>(state: &mut DesktopAppState<H>, tx: &mut Tx) {
    on_action(state, tx, ShellAction::CaptureTranslation);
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

fn enqueue_tray_action<H: DesktopCommandHandler>(
    handle: &AppHandle<DesktopAppState<H>>,
    action: ShellAction,
) {
    handle.update(move |state, tx| {
        state.enqueue(action);
        tx.request_poll();
    });
}

fn tray_spec() -> TraySpec {
    let pixels = (0..16 * 16)
        .flat_map(|_| [40_u8, 180_u8, 150_u8, 255_u8])
        .collect();
    let icon = TrayIcon::rgba(16, 16, pixels).template(true);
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

/// Run the native Rune desktop shell until the user exits.
pub fn run_desktop<H: DesktopCommandHandler>(handler: H) -> Result<(), String> {
    if !rune::single_instance("com.floatbean.desktop") {
        return Ok(());
    }

    let mut spec = AppSpec::without_init("浮豆", (480.0, 320.0), desktop_view::<H>);
    spec.poll = Some(desktop_poll::<H>);
    let app = App::new(spec)
        .with_state(DesktopAppState::new(handler))
        .global_shortcut("alt+shift+i", on_toggle::<H>)
        .global_shortcut("alt+shift+a", on_capture::<H>)
        .global_shortcut("alt+shift+t", on_capture_translation::<H>)
        .global_shortcut("alt+shift+d", on_translate_selection::<H>);
    let handle = app.handle();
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
                "show" => handle.show(),
                "exit" => handle.quit(),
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
    drop(tray);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeHandler {
        actions: Vec<ShellAction>,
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
    }
}

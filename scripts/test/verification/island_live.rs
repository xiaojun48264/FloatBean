//! Runs the production desktop host with an isolated identity and settings.
//! The worker deliberately has no screen, selection or clipboard access.
#[path = "../../../crates/floatbean/src/desktop_preferences.rs"]
mod desktop_preferences;
use desktop_preferences::DesktopPreferences;
use fb_ui::*;
use std::{sync::mpsc, time::Duration};

#[derive(Default)]
struct Fixture {
    prefs: DesktopPreferences,
    sender: Option<DesktopWake>,
    editor: Option<EditorSnapshot>,
    translation: Option<mpsc::Receiver<TranslationReply>>,
}
impl DesktopCommandHandler for Fixture {
    fn overlay_focus(&mut self, action: OverlayFocus) {
        self.prefs.overlay_focus(action);
    }
    fn before_tray_menu(&self) -> Option<DesktopWake> {
        Some(self.prefs.before_menu())
    }
    const APPLICATION_ID: &'static str = "com.floatbean.island.verification";
    fn start_preferences(&mut self) -> (fb_core::Preferences, String) {
        let (p, warning) = self.prefs.start(true);
        println!(
            "primary conflict={} metrics={:?} reduced={} mode={:?}",
            !warning.is_empty(),
            p.island.primary_metrics,
            p.island.reduced_motion,
            p.island.placement_mode
        );
        (p, warning)
    }
    fn shortcut_warning(&self) -> String {
        self.prefs.warning()
    }
    fn save_preferences(&mut self, p: &fb_core::Preferences) -> Result<(), String> {
        let result = self.prefs.apply(p);
        println!(
            "save success={} conflict={}",
            result.is_ok(),
            !self.prefs.warning().is_empty()
        );
        result
    }
    fn set_waker(&mut self, wake: DesktopWake) {
        self.prefs.set_waker(wake.clone());
        self.sender = Some(wake);
    }
    fn island_presented() {
        fb_win::prevent_island_click_activation();
    }
    fn island_pointer_hit(display: u64) -> bool {
        fb_win::island_pointer_hit(display)
    }
    fn island_environment() -> Option<IslandEnvironment> {
        let e = fb_win::island_environment()?;
        Some(IslandEnvironment {
            displays: e.displays,
            pointer: e.pointer,
            foreground: e.foreground,
            fullscreen: e.fullscreen,
            reduced_motion: e.reduced_motion,
        })
    }
    fn poll_shortcut(&mut self) -> Option<ShellAction> {
        let action = self.prefs.poll()?;
        println!("shortcut {action:?}");
        Some(action)
    }
    fn dispatch(&mut self, action: ShellAction) -> String {
        println!("dispatch {action:?}");
        match action {
            ShellAction::CaptureRegion | ShellAction::CaptureTranslation => {
                let mut snap = EditorSnapshot::new(320, 180, fb_core::Revision::new(1));
                snap.set_screenshot_available(true);
                snap.set_preview_pixels(vec![204u8; 320 * 180 * 4]);
                self.editor = Some(snap);
            }
            ShellAction::TranslateSelection => {
                let (tx, rx) = mpsc::channel();
                self.translation = Some(rx);
                let wake = self.sender.clone().unwrap();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(1250));
                    let _ = tx.send(TranslationReply {
                        input: TranslationInput {
                            id: 0,
                            text: "Test".into(),
                            target: fb_core::SelectionLanguage::Chinese,
                        },
                        output: Some("测试".into()),
                    });
                    wake();
                });
            }
            _ => {}
        }
        "验证窗口".into()
    }
    fn dispatch_editor(&mut self, cmd: EditorCommand) -> DesktopDispatch {
        if cmd == EditorCommand::Cancel {
            println!("editor cancel");
        }
        DesktopDispatch {
            status: String::new(),
            committed: true,
        }
    }
    fn editor_snapshot(&mut self) -> Option<EditorSnapshot> {
        self.editor.take()
    }
    fn selection_running(&self) -> bool {
        self.translation.is_some()
    }
    fn take_translation(&mut self) -> Option<TranslationReply> {
        let reply = self.translation.as_ref()?.try_recv().ok()?;
        self.translation = None;
        println!("result");
        Some(reply)
    }
    fn poll(&mut self) -> Option<String> {
        None
    }
}
fn main() {
    let path = fb_win::system_preferences_path().unwrap();
    let root = std::env::current_exe().unwrap();
    assert_eq!(path, root.parent().unwrap().join("FloatBean/settings.json"));
    let prefs = fb_core::PreferencesStore::at(path)
        .load()
        .unwrap()
        .preferences;
    for chord in [
        prefs.hotkeys.toggle_island,
        prefs.hotkeys.capture_region,
        prefs.hotkeys.capture_translation,
        prefs.hotkeys.translate_selection,
    ]
    .iter()
    .flatten()
    {
        assert!(
            (chord.starts_with("Ctrl+Alt+") || chord.starts_with("Alt+Ctrl+"))
                && chord.len() == 10
                && chord.ends_with(|c: char| c.is_ascii_digit())
        );
    }
    run_desktop(Fixture::default()).unwrap();
    println!("returned");
}

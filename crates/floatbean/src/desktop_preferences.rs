//! Only the confirmed primary instance opens the settings and registers hotkeys.
use fb_core::{Preferences, PreferencesStore};
use fb_ui::{DesktopWake, ShellAction};
use fb_win::{BindingError, GlobalHotkeys};

#[derive(Default)]
pub(super) struct DesktopPreferences {
    foreground: std::sync::Arc<std::sync::Mutex<fb_win::ForegroundReturn>>,
    store: Option<PreferencesStore>,
    current: Preferences,
    keys: Option<GlobalHotkeys>,
    installed: [Option<String>; 4],
    translation: bool,
}

fn bindings(p: &Preferences, translation: bool) -> [Option<&str>; 4] {
    let h = &p.hotkeys;
    [
        h.toggle_island.as_deref(),
        h.capture_region.as_deref(),
        h.capture_translation.as_deref(),
        h.translate_selection.as_deref().filter(|_| translation),
    ]
}

impl DesktopPreferences {
    pub fn before_menu(&self) -> DesktopWake {
        let foreground = self.foreground.clone();
        std::sync::Arc::new(move || foreground.lock().unwrap().remember())
    }
    pub fn overlay_focus(&self, action: fb_ui::OverlayFocus) {
        use fb_ui::OverlayFocus;
        let mut focus = self.foreground.lock().unwrap();
        match action {
            OverlayFocus::Remember => focus.remember(),
            OverlayFocus::Return => {
                focus.restore();
            }
            OverlayFocus::ReturnMain => {
                focus.restore_main();
            }
            OverlayFocus::Forget => focus.clear(),
        }
    }
    pub fn start(&mut self, translation: bool) -> (Preferences, String) {
        self.start_from(
            translation,
            fb_win::system_preferences_path().map(PreferencesStore::at),
        )
    }
    fn start_from(
        &mut self,
        translation: bool,
        store: Option<PreferencesStore>,
    ) -> (Preferences, String) {
        self.translation = translation;
        let mut warnings = Vec::new();
        if let Some(store) = store
            && let Ok(load) = store.load_and_migrate()
        {
            if load.reset_fields.iter().any(|s| s.starts_with("hotkeys.")) {
                warnings.push("部分快捷键无效或重复，已停用，请改绑".into());
            }
            self.current = load.preferences;
            self.store = Some(store);
        } else {
            warnings.push("无法读取设置，已保留原文件".to_owned());
        }
        self.keys = GlobalHotkeys::new().ok();
        self.installed = Default::default();
        self.retry_missing();
        let notice = self.warning();
        if !notice.is_empty() {
            warnings.push(notice);
        }
        (self.current.clone(), warnings.join(" · "))
    }
    fn retry_missing(&mut self) {
        for (i, chord) in bindings(&self.current, self.translation)
            .into_iter()
            .enumerate()
        {
            if let Some(chord) = chord
                && self.installed[i].is_none()
                && self
                    .keys
                    .as_mut()
                    .is_some_and(|k| k.bind(i, Some(chord)).is_ok())
            {
                self.installed[i] = Some(chord.to_owned());
            }
        }
    }
    pub fn warning(&self) -> String {
        bindings(&self.current, self.translation)
            .into_iter()
            .enumerate()
            .filter_map(|(i, chord)| chord.filter(|_| self.installed[i].is_none()))
            .map(|chord| format!("{chord} 不可用，请从托盘操作或改绑"))
            .collect::<Vec<_>>()
            .join(" · ")
    }
    pub fn apply(&mut self, next: &Preferences) -> Result<(), String> {
        next.validate()
            .map_err(|_| "请检查设置范围或重复快捷键".to_owned())?;
        let store = self.store.as_ref().ok_or("设置文件不可写，未更改")?;
        if next == &self.current {
            // No registration was changed by this edit. Retry failed startup
            // registrations independently and keep unresolved warnings visible.
            self.retry_missing();
            return Ok(());
        }
        let old = bindings(&self.current, self.translation);
        let requested = bindings(next, self.translation);
        let installed = self.installed.clone();
        let result = (|| {
            for (i, chord) in requested.into_iter().enumerate() {
                if old[i] == chord {
                    continue;
                }
                self.keys
                    .as_mut()
                    .ok_or("快捷键服务不可用")?
                    .bind(i, chord)
                    .map_err(|e| match e {
                        BindingError::Conflict => "该组合已被占用，请换一个",
                        BindingError::Invalid => "请输入修饰键与一个字母或数字",
                        BindingError::Unavailable => "快捷键服务不可用",
                    })?;
                self.installed[i] = chord.map(str::to_owned);
            }
            store.save(next).map_err(|_| "保存失败，未更改设置")
        })();
        if let Err(message) = result {
            for (i, chord) in installed.into_iter().enumerate().rev() {
                if self.installed[i] != chord {
                    if self
                        .keys
                        .as_mut()
                        .unwrap()
                        .bind(i, chord.as_deref())
                        .is_err()
                    {
                        return Err("原快捷键恢复失败，请通过托盘重新改绑".into());
                    }
                    self.installed[i] = chord;
                }
            }
            return Err(message.into());
        }
        self.current = next.clone();
        Ok(())
    }
    pub fn poll(&mut self) -> Option<ShellAction> {
        ShellAction::ALL.get(self.keys.as_mut()?.poll()?).copied()
    }
    pub fn set_waker(&mut self, wake: DesktopWake) {
        if let Some(keys) = &mut self.keys {
            keys.set_waker(wake);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "set FLOATBEAN_TEST_NATIVE_HOTKEYS=1 to register temporary non-default chords"]
    fn startup_conflict_then_rebind_and_restart_with_saved_settings() {
        if std::env::var("FLOATBEAN_TEST_NATIVE_HOTKEYS").as_deref() != Ok("1") {
            return;
        }
        let mut owner = GlobalHotkeys::new().unwrap();
        let mut candidates = (0..=9).map(|n| format!("Ctrl+Alt+Shift+{n}"));
        let occupied = candidates
            .find(|key| owner.bind(0, Some(key)).is_ok())
            .unwrap();
        let dir = std::env::temp_dir().join(format!(
            "floatbean-hotkey-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let store = PreferencesStore::at(dir.join("settings.json"));
        let mut prefs = Preferences::default();
        prefs.hotkeys.toggle_island = None;
        prefs.hotkeys.capture_region = Some(occupied.clone());
        prefs.hotkeys.capture_translation = None;
        prefs.hotkeys.translate_selection = None;
        store.save(&prefs).unwrap();
        assert_eq!(store.load().unwrap().preferences, prefs);
        let mut first = DesktopPreferences::default();
        let (loaded, warning) = first.start_from(false, Some(store.clone()));
        assert_eq!(loaded, prefs);
        assert!(warning.contains(&occupied) && warning.contains("托盘"));
        assert!(first.installed[1].is_none());
        // Saving an unchanged setting must not report a startup conflict on
        // the row the user happened to visit.
        first.apply(&prefs).unwrap();
        assert!(first.warning().contains(&occupied));
        assert!(!store.path().with_extension("bak").exists());
        prefs.island.reduced_motion = true;
        prefs.island.primary_metrics =
            vec![fb_core::IslandMetric::Disk, fb_core::IslandMetric::Memory];
        prefs.island.placement_mode = fb_core::IslandPlacementMode::PointerDisplay;
        first.apply(&prefs).unwrap();
        assert!(first.warning().contains(&occupied));
        let replacement = candidates
            .find(|key| {
                prefs.hotkeys.capture_region = Some(key.clone());
                first.apply(&prefs).is_ok()
            })
            .expect("a second unused temporary hotkey");
        assert!(first.warning().is_empty());
        assert_eq!(
            owner.bind(1, Some(&replacement)),
            Err(BindingError::Conflict)
        );
        // A conflicting replacement cannot change the user's saved binding.
        let mut rejected = prefs.clone();
        rejected.hotkeys.capture_region = Some(occupied.clone());
        assert_eq!(
            first.apply(&rejected).unwrap_err(),
            "该组合已被占用，请换一个"
        );
        assert_eq!(first.installed[1].as_ref(), Some(&replacement));
        assert_eq!(store.load().unwrap().preferences, prefs);
        // A read-only location must also restore the original registration when
        // the user tries to disable it. Use a child of the existing file to
        // force the write to fail without changing any permissions.
        first.store = Some(PreferencesStore::at(store.path().join("invalid.json")));
        let mut disabled = prefs.clone();
        disabled.hotkeys.capture_region = None;
        assert_eq!(first.apply(&disabled).unwrap_err(), "保存失败，未更改设置");
        assert_eq!(
            owner.bind(1, Some(&replacement)),
            Err(BindingError::Conflict)
        );
        assert_eq!(first.current, prefs);
        assert_eq!(store.load().unwrap().preferences, prefs);
        first.store = Some(store.clone());
        first.apply(&disabled).unwrap();
        assert_eq!(store.load().unwrap().preferences, disabled);
        owner.bind(1, Some(&replacement)).unwrap();
        owner.bind(1, None).unwrap();
        first.apply(&prefs).unwrap();
        drop(first);
        let mut restarted = DesktopPreferences::default();
        let (loaded, warning) = restarted.start_from(false, Some(store.clone()));
        assert_eq!(loaded, prefs);
        assert!(warning.is_empty());
        assert_eq!(
            owner.bind(1, Some(&replacement)),
            Err(BindingError::Conflict)
        );
        drop(restarted);
        owner.bind(1, Some(&replacement)).unwrap();
        drop(owner);
        std::fs::remove_file(store.path()).unwrap();
        std::fs::remove_file(store.path().with_extension("bak")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn saved_island_order_and_motion_survive_a_reload_without_registering_real_keys() {
        let dir = std::env::temp_dir().join(format!(
            "floatbean-prefs-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let store = PreferencesStore::at(dir.join("settings.json"));
        let mut adapter = DesktopPreferences {
            store: Some(store.clone()),
            ..Default::default()
        };
        let mut next = Preferences::default();
        next.island.primary_metrics =
            vec![fb_core::IslandMetric::Disk, fb_core::IslandMetric::Memory];
        next.island.reduced_motion = true;
        next.island.placement_mode = fb_core::IslandPlacementMode::EveryDisplay;
        adapter.apply(&next).unwrap();
        assert_eq!(store.load().unwrap().preferences, next);
        let mut duplicate = next.clone();
        duplicate.hotkeys.toggle_island = duplicate.hotkeys.capture_region.clone();
        assert!(adapter.apply(&duplicate).is_err());
        assert_eq!(store.load().unwrap().preferences, next);
        assert!(bindings(&next, false)[3].is_none());
        std::fs::remove_file(store.path()).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}

//! Save in the fullscreen Rune overlay so a separate chooser cannot be hidden behind it.

use super::view::{PillStyle, bar_button};
use super::*;
use rune::TextEdit;
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Debug)]
enum Reply {
    Places(Vec<(&'static str, String)>),
    Folders(PathBuf, Vec<(String, PathBuf)>, &'static str),
    Destination(PathBuf, bool),
    Error(&'static str),
}

type Job = Arc<Mutex<mpsc::Receiver<Reply>>>;

#[derive(Debug, Clone)]
pub(super) struct SaveDialog {
    directory: TextEdit,
    filename: TextEdit,
    places: Vec<(&'static str, String)>,
    folders: Option<Vec<(String, PathBuf)>>,
    error: &'static str,
    // Dropping the receiver cancels delivery on edit, dismissal, lock or
    // preview change. The worker only sees paths, never the screenshot.
    job: Option<Job>,
}

fn places() -> Vec<(&'static str, String)> {
    let mut places = Vec::new();
    if let Some(home) = std::env::home_dir() {
        for (label, dir) in [
            ("图片", "Pictures"),
            ("桌面", "Desktop"),
            ("下载", "Downloads"),
            ("个人目录", ""),
        ] {
            let path = home.join(dir);
            if path.is_dir()
                && let Some(path) = path.to_str()
            {
                places.push((label, path.to_owned()));
            }
        }
    }
    places
}

pub(super) fn open(s: &mut EditorSnapshot, tx: &mut Tx) {
    if !s.screenshot_available() || (s.selecting && s.crop.is_none()) {
        return;
    }
    let directory = std::env::home_dir()
        .and_then(|p| p.into_os_string().into_string().ok())
        .unwrap_or_default();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let mut dialog = SaveDialog {
        directory: TextEdit::new(directory),
        filename: TextEdit::new(format!("FloatBean-{stamp}")),
        places: Vec::new(),
        folders: None,
        error: "",
        job: None,
    };
    dialog.start(tx, || Reply::Places(places()));
    s.save_dialog = Some(dialog);
    tx.instant();
    tx.focus("editor-save-filename", true);
    tx.select_all_text("editor-save-filename");
}

fn destination(directory: &str, filename: &str) -> Result<PathBuf, &'static str> {
    let folder = PathBuf::from(directory.trim());
    if !folder.is_absolute() || !folder.is_dir() {
        return Err("请输入已存在文件夹的完整路径");
    }
    let name = filename.trim();
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "NUL" | "CON" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']) || matches!(n, "¹" | "²" | "³"))
    });
    if device
        || name.is_empty()
        || name.ends_with('.')
        || name.eq_ignore_ascii_case(".png")
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
    {
        return Err("请输入有效的文件名，不含路径或特殊符号");
    }
    let mut path = folder.join(name);
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        path = folder.join(format!("{name}.png"));
    }
    path.set_extension("png");
    if path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .encode_utf16()
        .count()
        + ".floatbean-tmp".len()
        > 255
    {
        return Err("文件名过长，请缩短后重试");
    }
    if path.is_dir() || path.try_exists().is_err() {
        return Err("无法访问该文件，请换个位置或文件名");
    }
    Ok(path)
}

impl SaveDialog {
    fn start(&mut self, tx: &mut Tx, work: impl FnOnce() -> Reply + Send + 'static) {
        use std::sync::atomic::AtomicUsize;
        static ACTIVE: AtomicUsize = AtomicUsize::new(0);
        self.job = None;
        if ACTIVE
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < 8).then_some(count + 1)
            })
            .is_err()
        {
            self.error = "目录访问繁忙，请稍后重试";
            return;
        }
        let (send, recv) = mpsc::channel();
        let result = std::thread::Builder::new()
            .name("floatbean-save-path".into())
            .spawn(move || {
                let result = work();
                ACTIVE.fetch_sub(1, Ordering::AcqRel);
                let _ = send.send(result);
            });
        if result.is_err() {
            ACTIVE.fetch_sub(1, Ordering::AcqRel);
            self.error = "无法检查保存位置";
        } else {
            self.job = Some(Arc::new(Mutex::new(recv)));
            self.error = "正在读取保存位置…";
            tx.request_poll();
        }
    }

    fn edited(&mut self) {
        self.job = None;
        self.error = "";
    }

    fn browse(&mut self, directory: PathBuf, tx: &mut Tx) {
        self.folders = None;
        // Navigation changes the destination immediately. A slow listing, a
        // filename edit or pressing Enter must never select the old folder.
        self.directory = TextEdit::new(directory.to_string_lossy());
        self.start(tx, move || Self::list(directory));
    }
    // Enumerate only when the user explicitly browses. Never scan subtrees
    // or load file contents, and keep large directories out of the view tree.
    fn list(directory: PathBuf) -> Reply {
        if !directory.is_absolute() {
            return Reply::Error("请先输入完整的目录路径");
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return Reply::Error("无法打开该目录，请换个位置");
        };
        let mut folders = Vec::new();
        let mut notice = "";
        for (i, entry) in entries.enumerate() {
            if i >= 4096 || folders.len() >= 128 {
                notice = "仅列出部分目录，可直接输入路径";
                break;
            }
            if let Ok(entry) = entry
                && entry.file_type().is_ok_and(|t| t.is_dir())
                && let Ok(name) = entry.file_name().into_string()
            {
                folders.push((name, entry.path()));
            }
        }
        folders.sort_unstable();
        if let Some(parent) = directory.parent() {
            folders.insert(0, ("↑  上一级".into(), parent.to_owned()));
        }
        Reply::Folders(directory, folders, notice)
    }
}

fn folder_list(folders: &[(String, PathBuf)], height: f32) -> El {
    let mut list = col().w_full();
    for (i, (name, path)) in folders.iter().enumerate() {
        let path = path.clone();
        list = list.child(
            row()
                .key(format!("editor-save-folder-{i}"))
                .role("button")
                .label(name)
                .w_full()
                .h(28.)
                .center_y()
                .hit()
                .cursor(Cursor::Pointer)
                .radius(6.)
                .hover_fill(Color::WHITE.alpha(0.12))
                .child(el().w(8.))
                .child(
                    theme::label(name, 12.5, 450., Color::WHITE)
                        .grow(1.)
                        .truncate(),
                )
                .on_press(move |s: &mut EditorSnapshot, tx: &mut Tx| {
                    if let Some(d) = &mut s.save_dialog {
                        d.browse(path.clone(), tx);
                    }
                }),
        );
    }
    col()
        .key("editor-save-folders")
        .w_full()
        .h(height)
        .scroll(rune::ScrollSpec::default())
        .radius(7.)
        .fill(Color::BLACK.alpha(0.16))
        .child(list)
}

fn submit(s: &mut EditorSnapshot, tx: &mut Tx) {
    let Some(dialog) = s.save_dialog.as_mut() else {
        return;
    };
    let folder = dialog.directory.text.clone();
    let name = dialog.filename.text.clone();
    dialog.start(tx, move || match destination(&folder, &name) {
        Ok(path) => match path.try_exists() {
            Ok(exists) => Reply::Destination(path, exists),
            Err(_) => Reply::Error("无法访问该文件，请换个位置或文件名"),
        },
        Err(message) => Reply::Error(message),
    });
}

pub(crate) fn poll(s: &mut EditorSnapshot, _: f64, tx: &mut Tx) -> bool {
    let Some(job) = s.save_dialog.as_ref().and_then(|d| d.job.as_ref()) else {
        return false;
    };
    let result = job.lock().unwrap().try_recv();
    let reply = match result {
        Err(mpsc::TryRecvError::Empty) => {
            tx.wake_after(std::time::Duration::from_millis(32));
            return false;
        }
        Err(mpsc::TryRecvError::Disconnected) => Reply::Error("无法检查保存位置"),
        Ok(reply) => reply,
    };
    apply_reply(s, tx, reply);
    true
}

fn apply_reply(s: &mut EditorSnapshot, tx: &mut Tx, reply: Reply) {
    let Some(dialog) = &mut s.save_dialog else {
        return;
    };
    tx.instant();
    dialog.edited();
    match reply {
        Reply::Error(message) => dialog.error = message,
        Reply::Places(places) => {
            if let Some((_, dir)) = places.first() {
                dialog.directory = TextEdit::new(dir);
            }
            dialog.places = places;
        }
        Reply::Folders(directory, folders, notice) => {
            dialog.directory = TextEdit::new(directory.to_string_lossy());
            dialog.folders = Some(folders);
            dialog.error = notice;
            tx.scroll_into_view("editor-save-folder-0");
        }
        Reply::Destination(path, exists) => {
            tx.blur();
            tx.instant();
            let crop = if s.selecting { s.crop } else { None };
            if exists {
                s.replace_prompt = Some((path, crop));
            } else {
                s.save_dialog = None;
                s.queue_save_confirmed(path, crop, false);
            }
        }
    }
}

fn cancel(s: &mut EditorSnapshot, tx: &mut Tx) {
    s.save_dialog = None;
    tx.blur();
    tx.instant();
    s.set_status("已取消保存，图片仍在");
}

pub(super) fn key(s: &mut EditorSnapshot, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Escape => cancel(s, tx),
        Key::Enter | Key::Command('s') => submit(s, tx),
        _ => return false,
    }
    true
}

fn field(
    key: &'static str,
    label: &'static str,
    edit: &TextEdit,
    access: fn(&mut SaveDialog) -> &mut TextEdit,
) -> El {
    rune::text_input(edit, TextStyle::new(13., 450.))
        .key(key)
        .label(label)
        .single_line()
        .w_full()
        .h(36.)
        .radius(8.)
        .padding(8.)
        .fill(Color::WHITE.alpha(0.09))
        .color(Color::WHITE)
        .border(
            1.,
            if edit.focused {
                theme::hud_mint()
            } else {
                Color::WHITE.alpha(0.18)
            },
        )
        .on_edit(move |s: &mut EditorSnapshot| {
            access(s.save_dialog.as_mut().expect("save dialog is open"))
        })
        .on_input_change(|s: &mut EditorSnapshot, _| {
            if let Some(d) = &mut s.save_dialog {
                d.edited();
            }
        })
        .on_input_key(self::key)
        .on_submit(submit)
}

pub(super) fn view(dialog: &SaveDialog, (vw, vh): (f32, f32)) -> El {
    let mut shortcuts = row().w_full().gap(6.);
    for (label, path) in &dialog.places {
        let path = path.clone();
        shortcuts = shortcuts.child(
            el().key(format!("save-place-{label}"))
                .role("button")
                .label(*label)
                .hit()
                .cursor(Cursor::Pointer)
                .grow(1.)
                .w(0.)
                .h(26.)
                .radius(6.)
                .center()
                .fill(Color::WHITE.alpha(0.07))
                .hover_fill(Color::WHITE.alpha(0.16))
                .child(theme::label(*label, 12., 500., Color::WHITE))
                .on_press(move |s: &mut EditorSnapshot, tx: &mut Tx| {
                    if let Some(d) = &mut s.save_dialog {
                        d.edited();
                        d.directory = TextEdit::new(path.clone());
                        d.folders = None;
                        d.error = "";
                        tx.focus("editor-save-filename", true);
                    }
                }),
        );
    }
    shortcuts = shortcuts.child(
        bar_button(
            "editor-save-browse",
            if dialog.folders.is_some() {
                "收起"
            } else {
                "浏览"
            },
            "浏览文件夹",
            60.,
            26.,
            None,
            PillStyle::Elevated,
        )
        .on_press(|s: &mut EditorSnapshot, tx: &mut Tx| {
            if let Some(d) = &mut s.save_dialog {
                tx.instant();
                if d.folders.take().is_none() {
                    d.browse(PathBuf::from(d.directory.text.trim()), tx);
                }
            }
        }),
    );
    let caption = |text| theme::label(text, 12., 500., theme::hud_ink_secondary());
    let mut panel = col()
        .key("editor-save-dialog")
        .role("dialog")
        .label("另存为 PNG")
        .modal_tx(false, cancel)
        .w((vw - 32.).clamp(280., 490.))
        .padding(18.)
        .gap(10.)
        .radius(15.)
        .fill(theme::hud_notice_bg())
        .border(1., Color::WHITE.alpha(0.18))
        .shadow(14., 36., Color::BLACK.alpha(0.55))
        .child(theme::label("另存为 PNG", 16., 650., Color::WHITE))
        .child(caption("保存位置 · 可粘贴文件夹路径"))
        .child(
            field(
                "editor-save-directory",
                "保存位置",
                &dialog.directory,
                |d| &mut d.directory,
            )
            .on_focus_change(|s: &mut EditorSnapshot, focused, _| {
                if focused && let Some(dialog) = &mut s.save_dialog {
                    dialog.folders = None;
                }
            }),
        )
        .child(shortcuts);
    if let Some(folders) = &dialog.folders {
        panel = panel.child(folder_list(folders, (vh - 320.).clamp(30., 168.)));
    }
    let panel = panel
        .child(caption("文件名 · 自动添加 .png"))
        .child(field(
            "editor-save-filename",
            "文件名",
            &dialog.filename,
            |d| &mut d.filename,
        ))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(
                    theme::label(dialog.error, 12., 500., theme::hud_danger())
                        .key("editor-save-error")
                        .grow(1.)
                        .wrap_anywhere(),
                )
                .child(
                    bar_button(
                        "editor-save-cancel",
                        "取消",
                        "取消（Esc）",
                        70.,
                        32.,
                        None,
                        PillStyle::Elevated,
                    )
                    .on_press(cancel),
                )
                .child(
                    bar_button(
                        "editor-save-confirm",
                        "保存",
                        "保存（Enter）",
                        78.,
                        32.,
                        None,
                        PillStyle::Primary,
                    )
                    .on_press(submit),
                ),
        );
    el().key("editor-save-backdrop")
        .absolute(0., 0.)
        .size(vw, vh)
        .center()
        .hit()
        .fill(Color::BLACK.alpha(0.42))
        .child(panel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::{click_editor, crop_runtime};

    fn complete_job(rt: &mut rune::Runtime<EditorSnapshot>) {
        let job = rt
            .state
            .save_dialog
            .as_ref()
            .unwrap()
            .job
            .as_ref()
            .expect("missing pending folder lookup")
            .clone();
        let reply = job
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        rt.update(|s, tx| apply_reply(s, tx, reply));
        rt.frame(0.016);
    }

    #[test]
    fn save_button_and_shortcut_use_the_same_overlay_and_preserve_the_crop() {
        let mut rt = crop_runtime();
        let rect = rt.state.crop.unwrap();
        click_editor(&mut rt, "editor-submit-png");
        assert!(rt.find("editor-save-dialog").is_some());
        click_editor(&mut rt, "editor-save-cancel");
        assert!(rt.state.take_commands().is_empty());
        assert!(rt.state.save_dialog.is_none());
        rt.update(|s, tx| {
            assert!(editor_key(
                s,
                &KeyEvent {
                    key: Key::Command('s'),
                    mods: Default::default()
                },
                tx
            ));
        });
        rt.frame(0.016);
        let dir = std::env::temp_dir();
        let filename = format!("浮豆.ui-test-{}", std::process::id());
        rt.update(|s, _| {
            let dialog = s.save_dialog.as_mut().unwrap();
            dialog.directory = TextEdit::new(dir.to_str().unwrap());
            dialog.filename = TextEdit::new(&filename);
        });
        rt.frame(0.016);
        click_editor(&mut rt, "editor-save-confirm");
        complete_job(&mut rt);
        assert_eq!(
            rt.state.take_commands(),
            [EditorCommand::CommitSelection {
                rect,
                next: PostSelectAction::SaveTo {
                    path: dir.join(format!("{filename}.png")),
                    replace: false
                }
            }]
        );
    }

    #[test]
    fn keyboard_submission_and_cancel_after_collision_preserve_the_edited_name() {
        let mut rt = crop_runtime();
        let dir = std::env::temp_dir();
        let name = format!("floatbean-collision-{}", std::process::id());
        let existing = dir.join(format!("{name}.png"));
        std::fs::File::create_new(&existing).unwrap();
        click_editor(&mut rt, "editor-submit-png");
        rt.update(|s, tx| {
            let d = s.save_dialog.as_mut().unwrap();
            d.directory = TextEdit::new(dir.to_str().unwrap());
            d.filename = TextEdit::new(&name);
            tx.focus("editor-save-filename", true);
        });
        rt.frame(0.016);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Default::default(),
        });
        rt.frame(0.016);
        complete_job(&mut rt);
        std::fs::remove_file(&existing).unwrap();
        assert_eq!(rt.state.replace_prompt_path(), Some(existing.as_path()));
        assert!(rt.state.take_commands().is_empty());
        click_editor(&mut rt, "editor-replace-cancel");
        assert_eq!(rt.state.save_dialog.as_ref().unwrap().filename.text, name);
        click_editor(&mut rt, "editor-save-cancel");
        assert!(rt.state.take_commands().is_empty());
    }

    #[test]
    fn choosing_a_directory_changes_the_output_and_a_new_preview_cancels_the_dialog() {
        let dir = std::env::temp_dir().join(format!("fb-save-browser-{}", std::process::id()));
        let folder = dir.join("截图");
        std::fs::create_dir_all(&folder).unwrap();
        let mut rt = crop_runtime();
        click_editor(&mut rt, "editor-submit-png");
        rt.update(|s, _| {
            s.save_dialog.as_mut().unwrap().directory = TextEdit::new(dir.to_str().unwrap())
        });
        rt.frame(0.016);
        click_editor(&mut rt, "editor-save-browse");
        complete_job(&mut rt);
        click_editor(&mut rt, "editor-save-folder-1");
        assert_eq!(
            rt.state.save_dialog.as_ref().unwrap().directory.text,
            folder.to_str().unwrap()
        );
        complete_job(&mut rt);
        assert_eq!(
            rt.state.save_dialog.as_ref().unwrap().directory.text,
            folder.to_str().unwrap()
        );
        std::fs::remove_dir(folder).unwrap();
        std::fs::remove_dir(dir).unwrap();
        rt.update(|s, tx| {
            let mut changed = EditorSnapshot::new(400, 250, s.revision().next());
            changed.set_screenshot_available(true);
            s.apply_worker_snapshot(changed, tx);
        });
        rt.frame(0.016);
        assert!(!rt.state.has_modal());
        assert!(rt.state.take_commands().is_empty());
    }

    #[test]
    fn submit_during_navigation_uses_the_new_path_even_before_the_listing_arrives() {
        let mut rt = crop_runtime();
        click_editor(&mut rt, "editor-submit-png");
        let target = std::env::temp_dir();
        let expected = target.join(format!("fb-navigation-{}.png", std::process::id()));
        rt.update(|s, tx| {
            let d = s.save_dialog.as_mut().unwrap();
            d.directory = TextEdit::new("C:\\old");
            d.filename = TextEdit::new(expected.file_name().unwrap().to_str().unwrap());
            d.browse(target.clone(), tx);
            submit(s, tx);
        });
        complete_job(&mut rt);
        assert!(
            matches!(rt.state.take_commands().as_slice(),[EditorCommand::CommitSelection{next:PostSelectAction::SaveTo{path,..},..}] if path==&expected)
        );
    }

    #[test]
    fn invalid_name_cannot_escape_the_chosen_directory() {
        let dir = std::env::temp_dir();
        for name in [
            "",
            "../escape",
            "D:\\other",
            "foo:bar",
            "test.",
            ".png",
            "nul.png",
            "COM1",
            "COM¹.png",
            "lpt²",
        ] {
            assert!(destination(dir.to_str().unwrap(), name).is_err());
        }
        assert_eq!(
            destination(dir.to_str().unwrap(), "a.b.PNG").unwrap(),
            dir.join("a.b.png")
        );
    }
}

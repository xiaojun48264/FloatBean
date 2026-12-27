//! One Win32 message queue owns all four global shortcuts. It never installs
//! a keyboard hook. Modifier aliases are normalized before testing uniqueness.
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
use windows::Win32::{
    Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, LPARAM, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
            RegisterHotKey, UnregisterHotKey,
        },
        WindowsAndMessaging::{
            GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
            WM_QUIT,
        },
    },
};

const ACTIONS: usize = 4;
const APPLY_BINDING: u32 = WM_APP + 1;
type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingError {
    Invalid,
    Conflict,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chord {
    modifiers: HOT_KEY_MODIFIERS,
    key: u32,
}

fn parse(text: &str) -> Result<Chord, BindingError> {
    let (prefix, key) = text.rsplit_once('+').ok_or(BindingError::Invalid)?;
    let [key] = key.trim().as_bytes() else {
        return Err(BindingError::Invalid);
    };
    if !key.is_ascii_alphanumeric() {
        return Err(BindingError::Invalid);
    }
    let mut modifiers = MOD_NOREPEAT;
    for name in prefix.split('+') {
        let flag = match name.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            "win" | "windows" | "meta" | "super" => MOD_WIN,
            _ => return Err(BindingError::Invalid),
        };
        if modifiers.contains(flag) {
            return Err(BindingError::Invalid);
        }
        modifiers |= flag;
    }
    Ok(Chord {
        modifiers,
        key: u32::from(key.to_ascii_uppercase()),
    })
}

trait Backend {
    fn register(&mut self, id: i32, chord: Chord) -> Result<(), BindingError>;
    fn unregister(&mut self, id: i32) -> bool;
}

struct Native;
impl Backend for Native {
    fn register(&mut self, id: i32, chord: Chord) -> Result<(), BindingError> {
        unsafe { RegisterHotKey(None, id, chord.modifiers, chord.key) }.map_err(|e| {
            if e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
                BindingError::Conflict
            } else {
                BindingError::Unavailable
            }
        })
    }
    fn unregister(&mut self, id: i32) -> bool {
        unsafe { UnregisterHotKey(None, id) }.is_ok()
    }
}

#[derive(Default)]
struct Registry {
    slots: [Option<(i32, Chord)>; ACTIONS],
    retired: Vec<i32>,
    next: i32,
}

impl Registry {
    fn bind(
        &mut self,
        action: usize,
        chord: Option<Chord>,
        backend: &mut impl Backend,
    ) -> Result<Option<i32>, BindingError> {
        self.retired.retain(|id| !backend.unregister(*id));
        let &old = self.slots.get(action).ok_or(BindingError::Invalid)?;
        if old.map(|(_, key)| key) == chord {
            return Ok(old.map(|(id, _)| id));
        }
        let new = if let Some(key) = chord {
            if self.slots.iter().flatten().any(|(_, k)| *k == key) {
                return Err(BindingError::Conflict);
            }
            // A posted WM_HOTKEY can outlive the registration. Never recycle IDs in
            // this queue, even after a successful unregister.
            if self.next == 0xbfff {
                return Err(BindingError::Unavailable);
            }
            let id = self.next + 1;
            backend.register(id, key)?;
            self.next = id;
            Some((id, key))
        } else {
            None
        };
        self.slots[action] = new;
        if let Some((id, _)) = old
            && !backend.unregister(id)
        {
            self.retired.push(id);
        }
        Ok(new.map(|(id, _)| id))
    }

    fn cleanup(self, backend: &mut impl Backend) {
        for id in self
            .retired
            .into_iter()
            .chain(self.slots.into_iter().flatten().map(|(id, _)| id))
        {
            backend.unregister(id);
        }
    }
}

struct Request {
    action: usize,
    chord: Option<Chord>,
}

type Slot = Arc<Mutex<Option<Request>>>;
type Reply = Result<Option<i32>, BindingError>;

/// Own this on the desktop event thread and bind only after single-instance
/// negotiation. Call poll() until empty after each wake.
pub struct GlobalHotkeys {
    thread_id: u32,
    worker: Option<JoinHandle<()>>,
    request: Slot,
    replies: mpsc::Receiver<Reply>,
    events: mpsc::Receiver<i32>,
    current: [Option<i32>; ACTIONS],
    wake: Arc<Mutex<Option<Wake>>>,
    stopping: Arc<AtomicBool>,
}

impl GlobalHotkeys {
    pub fn new() -> io::Result<Self> {
        Self::start(Native)
    }

    fn start(mut backend: impl Backend + Send + 'static) -> io::Result<Self> {
        let request = Slot::default();
        let pending = request.clone();
        let wake: Arc<Mutex<Option<Wake>>> = Default::default();
        let notify = wake.clone();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let (ready, handle) = mpsc::channel();
        let (result, replies) = mpsc::channel();
        let (press, events) = mpsc::sync_channel(32);
        let worker = thread::Builder::new()
            .name("floatbean-hotkeys".into())
            .spawn(move || {
                let mut registry = Registry::default();
                let mut msg = MSG::default();
                // A thread does not own a message queue until its first user32 call.
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                }
                if ready.send(unsafe { GetCurrentThreadId() }).is_err() {
                    return;
                }
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                    // If the queue is full, posting WM_QUIT may fail. Stop on the
                    // next queued message anyway and release every registration.
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    match msg.message {
                        APPLY_BINDING => {
                            let Some(req) = pending.lock().unwrap().take() else {
                                continue;
                            };
                            if result
                                .send(registry.bind(req.action, req.chord, &mut backend))
                                .is_err()
                            {
                                break;
                            }
                        }
                        WM_HOTKEY => {
                            let id = msg.wParam.0 as i32;
                            if registry.slots.iter().flatten().any(|(i, _)| *i == id)
                                && press.try_send(id).is_ok()
                            {
                                let callback = notify.lock().unwrap().clone();
                                if let Some(wake) = callback {
                                    wake()
                                }
                            }
                        }
                        _ => {}
                    }
                }
                registry.cleanup(&mut backend);
            })?;
        let thread_id = handle.recv().map_err(io::Error::other)?;
        Ok(Self {
            thread_id,
            worker: Some(worker),
            request,
            replies,
            events,
            current: [None; ACTIONS],
            wake,
            stopping,
        })
    }

    /// A wake callback should only enqueue an event, without waiting on the UI.
    pub fn set_waker(&mut self, wake: Wake) {
        *self.wake.lock().unwrap() = Some(wake);
    }

    /// Index in ShellAction::ALL. None disables this action; a failed change
    /// leaves the last working chord and any queued events for it intact.
    pub fn bind(&mut self, action: usize, chord: Option<&str>) -> Result<(), BindingError> {
        if action >= ACTIONS {
            return Err(BindingError::Invalid);
        }
        let chord = chord.map(parse).transpose()?;
        {
            let mut slot = self.request.lock().unwrap();
            // Publish only on successful posting. The consumer takes the same lock.
            unsafe { PostThreadMessageW(self.thread_id, APPLY_BINDING, WPARAM(0), LPARAM(0)) }
                .map_err(|_| BindingError::Unavailable)?;
            *slot = Some(Request { action, chord });
        }
        self.current[action] = self
            .replies
            .recv()
            .map_err(|_| BindingError::Unavailable)??;
        Ok(())
    }

    pub fn poll(&mut self) -> Option<usize> {
        while let Ok(id) = self.events.try_recv() {
            if let Some(action) = self.current.iter().position(|&bound| bound == Some(id)) {
                return Some(action);
            }
        }
        None
    }
}

impl Drop for GlobalHotkeys {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.stopping.store(true, Ordering::Release);
            if !worker.is_finished()
                && unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) }
                    .is_err()
            {
                return;
            }
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        calls: Vec<i32>,
        fail_once: bool,
    }
    impl Backend for Fake {
        fn register(&mut self, id: i32, key: Chord) -> Result<(), BindingError> {
            self.calls.push(id);
            if key.key == u32::from(b'A') {
                Err(BindingError::Conflict)
            } else {
                Ok(())
            }
        }
        fn unregister(&mut self, id: i32) -> bool {
            self.calls.push(-id);
            !std::mem::take(&mut self.fail_once)
        }
    }
    #[test]
    fn normalized_chords_require_modifiers_and_never_reserve_escape() {
        assert_eq!(parse("Alt+Ctrl+i"), parse("Control+alt+I"));
        assert!(
            parse("Win+Shift+7")
                .unwrap()
                .modifiers
                .contains(MOD_NOREPEAT)
        );
        for invalid in [
            "Ctrl+Escape",
            "I",
            "Shift+",
            "Ctrl+Control+B",
            "AA+S",
            "Alt+F12",
        ] {
            assert_eq!(parse(invalid), Err(BindingError::Invalid));
        }
    }
    #[test]
    fn rebind_registers_first_retries_cleanup_and_preserves_working_shortcuts_on_conflict() {
        let mut registry = Registry::default();
        let mut backend = Fake::default();
        let apply = |keys: &mut Registry, os: &mut Fake, slot, text| {
            keys.bind(slot, Some(parse(text).unwrap()), os)
        };
        assert_eq!(
            apply(&mut registry, &mut backend, 1, "Alt+Shift+A"),
            Err(BindingError::Conflict)
        );
        assert_eq!(
            apply(&mut registry, &mut backend, 1, "Alt+Shift+B"),
            Ok(Some(1))
        );
        assert_eq!(
            apply(&mut registry, &mut backend, 0, "Shift+Alt+b"),
            Err(BindingError::Conflict)
        );
        assert_eq!(
            apply(&mut registry, &mut backend, 1, "Alt+Shift+A"),
            Err(BindingError::Conflict)
        );
        assert_eq!(
            apply(&mut registry, &mut backend, 1, "Alt+Shift+B"),
            Ok(Some(1))
        );
        backend.fail_once = true;
        assert_eq!(
            apply(&mut registry, &mut backend, 1, "Ctrl+Shift+C"),
            Ok(Some(2))
        );
        assert_eq!(backend.calls, [1, 1, 2, 2, -1]);
        assert_eq!(registry.bind(1, None, &mut backend), Ok(None));
        assert_eq!(backend.calls, [1, 1, 2, 2, -1, -1, -2]);
    }

    #[test]
    #[ignore = "set FLOATBEAN_TEST_NATIVE_HOTKEYS=1 to register temporary non-default chords"]
    fn native_hotkey_conflict_preserves_binding_and_releases_on_rebind() {
        if std::env::var("FLOATBEAN_TEST_NATIVE_HOTKEYS").as_deref() != Ok("1") {
            eprintln!("skipping live hotkey registration (explicit opt-in required)");
            return;
        }

        let mut owner = GlobalHotkeys::new().unwrap();
        let mut client = GlobalHotkeys::new().unwrap();
        let mut candidates = (0..=9).rev().map(|n| format!("Ctrl+Alt+Shift+{n}"));
        let mut reserve = |keys: &mut GlobalHotkeys, action| {
            candidates
                .find(|s| keys.bind(action, Some(s)).is_ok())
                .expect("need two unused Ctrl+Alt+Shift+digit chords")
        };
        let occupied = reserve(&mut owner, 0);
        assert_eq!(client.bind(1, Some(&occupied)), Err(BindingError::Conflict));
        assert_eq!(client.current[1], None);
        let original = reserve(&mut client, 1);
        let old_id = client.current[1].unwrap();
        assert_eq!(client.bind(1, Some(&occupied)), Err(BindingError::Conflict));
        assert_eq!(client.current[1], Some(old_id));
        // Check the OS still holds the original chord, independently of the cache.
        assert_eq!(owner.bind(0, Some(&original)), Err(BindingError::Conflict));
        owner.bind(0, None).unwrap();
        client.bind(1, Some(&occupied)).unwrap();
        let new_id = client.current[1].unwrap();
        assert_ne!(old_id, new_id);
        owner.bind(0, Some(&original)).unwrap();

        let (tx, rx) = mpsc::channel();
        client.set_waker(Arc::new(move || tx.send(()).unwrap()));
        for (id, text) in [(old_id, &original), (new_id, &occupied)] {
            let key = parse(text).unwrap();
            let bits = (key.key << 16) | (key.modifiers.0 & !MOD_NOREPEAT.0);
            // Only post to our client's private thread. No system input is generated.
            unsafe {
                PostThreadMessageW(
                    client.thread_id,
                    WM_HOTKEY,
                    WPARAM(id as usize),
                    LPARAM(bits as isize),
                )
                .unwrap();
            }
        }
        // Wait for both notifications before checking the callback count.
        client.bind(1, Some(&occupied)).unwrap();
        assert_eq!(rx.try_iter().count(), 1);
        assert_eq!(client.poll(), Some(1));
        assert_eq!(client.poll(), None);
        drop(client);
        owner.bind(0, Some(&occupied)).unwrap();
        owner.bind(0, None).unwrap();
        drop(owner);
        eprintln!("live conflict, rebind, stale message rejection and release verified");
    }

    #[test]
    fn native_queue_ignores_old_posted_messages_and_wakes_once_per_current_event() {
        // Post test notifications only to our own queue. The registrar is a fake.
        let mut keys = GlobalHotkeys::start(Fake::default()).unwrap();
        let (tx, rx) = mpsc::channel();
        keys.set_waker(Arc::new(move || tx.send(()).unwrap()));
        let thread_id = keys.thread_id;
        let post = |id| unsafe {
            PostThreadMessageW(thread_id, WM_HOTKEY, WPARAM(id), LPARAM(0)).unwrap()
        };
        keys.bind(1, Some("Alt+Shift+B")).unwrap();
        post(1);
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        keys.bind(1, Some("Alt+Shift+C")).unwrap();
        post(1);
        post(2);
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert_eq!(keys.poll(), Some(1));
        assert_eq!(keys.poll(), None);
        keys.bind(1, None).unwrap();
        assert!(rx.try_recv().is_err());
    }
}

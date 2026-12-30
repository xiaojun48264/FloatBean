//! Windows selection automation behind an injectable UI Automation adapter.
//!
//! The adapter boundary keeps COM and UI-thread details in `fb-win`. The coordinator receives a
//! value snapshot and applies privacy and focus rules without clipboard access.

use std::collections::VecDeque;
#[cfg(windows)]
use std::sync::mpsc::{self, Sender};
#[cfg(windows)]
use std::thread::JoinHandle;
#[cfg(windows)]
use std::time::{Duration, Instant};

use fb_core::{AutomationSelection, SelectionAutomation, SelectionQueryError};

/// Native UI Automation implementations provide one focused selection snapshot per query.
pub trait UiAutomationAdapter: Send {
    fn query_selection(&mut self) -> Result<AutomationSelection, SelectionQueryError>;
}

impl<T> UiAutomationAdapter for T
where
    T: SelectionAutomation + Send,
{
    fn query_selection(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        self.query()
    }
}

#[derive(Debug, Default)]
pub struct MemorySelectionAutomation {
    responses: VecDeque<Result<AutomationSelection, SelectionQueryError>>,
    queries: usize,
}

impl MemorySelectionAutomation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_response(response: AutomationSelection) -> Self {
        let mut automation = Self::new();
        automation.push_selection(response);
        automation
    }

    pub fn push(&mut self, response: Result<AutomationSelection, SelectionQueryError>) {
        self.responses.push_back(response);
    }

    pub fn push_selection(&mut self, selection: AutomationSelection) {
        self.push(Ok(selection));
    }

    pub fn push_error(&mut self, error: SelectionQueryError) {
        self.push(Err(error));
    }

    pub const fn query_count(&self) -> usize {
        self.queries
    }
}

impl SelectionAutomation for MemorySelectionAutomation {
    fn query(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        self.queries = self.queries.saturating_add(1);
        self.responses
            .pop_front()
            .unwrap_or(Err(SelectionQueryError::Unavailable))
    }
}

/// UI Automation adapter. On Windows it owns a long-lived COM worker. Other hosts can inject a
/// platform adapter or a deterministic snapshot with `with_adapter`.
#[derive(Debug)]
pub struct NativeUiAutomation {
    snapshot: Option<AutomationSelection>,
    #[cfg(windows)]
    worker: Option<UiAutomationWorker>,
}

#[cfg(windows)]
#[derive(Debug)]
struct UiAutomationWorker {
    requests: Sender<Sender<Result<AutomationSelection, SelectionQueryError>>>,
    _thread: JoinHandle<()>,
}

impl NativeUiAutomation {
    /// Construct an adapter for a focused snapshot obtained by the platform event thread.
    /// The COM implementation can replace this constructor without changing the coordinator.
    pub fn with_snapshot(snapshot: AutomationSelection) -> Self {
        Self {
            snapshot: Some(snapshot),
            #[cfg(windows)]
            worker: None,
        }
    }
}

impl Default for NativeUiAutomation {
    fn default() -> Self {
        #[cfg(windows)]
        {
            let (requests, request_rx) =
                mpsc::channel::<Sender<Result<AutomationSelection, SelectionQueryError>>>();
            let thread = std::thread::Builder::new()
                .name("floatbean-uia".to_owned())
                .spawn(move || {
                    while let Ok(response_tx) = request_rx.recv() {
                        let result = query_windows_selection(Duration::from_millis(500));
                        let _ = response_tx.send(result);
                    }
                })
                .expect("UI Automation worker thread must start");
            Self {
                snapshot: None,
                worker: Some(UiAutomationWorker {
                    requests,
                    _thread: thread,
                }),
            }
        }
        #[cfg(not(windows))]
        {
            Self { snapshot: None }
        }
    }
}

impl UiAutomationAdapter for NativeUiAutomation {
    fn query_selection(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        if let Some(snapshot) = self.snapshot.take() {
            return Ok(snapshot);
        }
        #[cfg(windows)]
        {
            let Some(worker) = self.worker.as_ref() else {
                return Err(SelectionQueryError::Unavailable);
            };
            let (response_tx, response_rx) = mpsc::channel();
            worker
                .requests
                .send(response_tx)
                .map_err(|_| SelectionQueryError::Unavailable)?;
            response_rx
                .recv_timeout(Duration::from_millis(500))
                .map_err(|_| SelectionQueryError::TimedOut)?
        }
        #[cfg(not(windows))]
        {
            Err(SelectionQueryError::Unavailable)
        }
    }
}

#[cfg(windows)]
fn query_windows_selection(timeout: Duration) -> Result<AutomationSelection, SelectionQueryError> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
        UIA_TextPatternId,
    };

    let started = Instant::now();
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|_| SelectionQueryError::Unavailable)?;
        let result = (|| {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .map_err(|_| SelectionQueryError::Unavailable)?;
            let before = automation
                .GetFocusedElement()
                .map_err(|_| SelectionQueryError::AccessDenied)?;
            let focused = fb_core::FocusId::new(runtime_focus_id(&before)?);
            if before
                .CurrentIsPassword()
                .map_err(|_| SelectionQueryError::AccessDenied)?
                .into()
            {
                return Ok(AutomationSelection::password(focused));
            }
            let pattern: IUIAutomationTextPattern =
                before
                    .GetCurrentPatternAs(UIA_TextPatternId)
                    .map_err(|_| SelectionQueryError::Unavailable)?;
            let ranges = pattern
                .GetSelection()
                .map_err(|_| SelectionQueryError::AccessDenied)?;
            let count = ranges
                .Length()
                .map_err(|_| SelectionQueryError::AccessDenied)?;
            if count == 0 {
                return Ok(AutomationSelection::readable(focused, ""));
            }
            let mut text = String::new();
            for index in 0..count {
                let range = ranges
                    .GetElement(index)
                    .map_err(|_| SelectionQueryError::AccessDenied)?;
                text.push_str(
                    &range
                        .GetText(-1)
                        .map_err(|_| SelectionQueryError::AccessDenied)?
                        .to_string(),
                );
            }
            if started.elapsed() > timeout {
                return Err(SelectionQueryError::TimedOut);
            }
            let after: IUIAutomationElement = automation
                .GetFocusedElement()
                .map_err(|_| SelectionQueryError::AccessDenied)?;
            let focus_after = fb_core::FocusId::new(runtime_focus_id(&after)?);
            Ok(AutomationSelection {
                focused,
                focus_after_query: focus_after,
                readable: true,
                password: false,
                text,
                elapsed_ms: started.elapsed().as_millis() as u64,
            })
        })();
        CoUninitialize();
        result
    }
}

#[cfg(windows)]
unsafe fn runtime_focus_id(
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
) -> Result<u64, SelectionQueryError> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::slice;
    use windows::Win32::System::Com::SAFEARRAY;
    use windows::Win32::System::Ole::{
        SafeArrayAccessData, SafeArrayDestroy, SafeArrayUnaccessData,
    };

    let array = unsafe {
        element
            .GetRuntimeId()
            .map_err(|_| SelectionQueryError::AccessDenied)?
    };
    if array.is_null() {
        return Err(SelectionQueryError::Unavailable);
    }
    let array = array as *const SAFEARRAY;
    let mut data = core::ptr::null_mut();
    let result = (|| {
        unsafe {
            SafeArrayAccessData(array, &mut data).map_err(|_| SelectionQueryError::AccessDenied)?;
        }
        let len = unsafe { (*array).rgsabound[0].cElements as usize };
        let values = unsafe { slice::from_raw_parts(data as *const i32, len) };
        let mut hasher = DefaultHasher::new();
        values.hash(&mut hasher);
        Ok(hasher.finish())
    })();
    unsafe {
        let _ = SafeArrayUnaccessData(array);
        let _ = SafeArrayDestroy(array);
    }
    result
}

pub struct WindowsSelectionAutomation {
    adapter: Box<dyn UiAutomationAdapter>,
}

impl std::fmt::Debug for WindowsSelectionAutomation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WindowsSelectionAutomation")
            .finish_non_exhaustive()
    }
}

impl WindowsSelectionAutomation {
    /// Build the production boundary around a native or test UI Automation adapter.
    pub fn with_adapter<A>(adapter: A) -> Self
    where
        A: UiAutomationAdapter + 'static,
    {
        Self {
            adapter: Box::new(adapter),
        }
    }

    pub fn native() -> Self {
        Self::with_adapter(NativeUiAutomation::default())
    }

    /// Build the production boundary from one platform-owned UI Automation snapshot.
    pub fn from_snapshot(snapshot: AutomationSelection) -> Self {
        Self::with_adapter(NativeUiAutomation::with_snapshot(snapshot))
    }
}

impl Default for WindowsSelectionAutomation {
    fn default() -> Self {
        Self::native()
    }
}

impl SelectionAutomation for WindowsSelectionAutomation {
    fn query(&mut self) -> Result<AutomationSelection, SelectionQueryError> {
        self.adapter.query_selection()
    }
}

/// Numeric focus identity only. No selection is read on the event thread.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SelectionFocus(usize, usize, u32, u32);

impl SelectionFocus {
    #[cfg(windows)]
    pub fn current() -> Option<Self> {
        use windows::Win32::UI::WindowsAndMessaging::{
            GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId,
        };
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetGUIThreadInfo(0, &mut info) }.ok()?;
        if info.hwndActive.is_invalid() || info.hwndFocus.is_invalid() {
            return None;
        }
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(info.hwndFocus, Some(&mut pid)) };
        (tid != 0 && pid != 0).then_some(Self(
            info.hwndActive.0 as usize,
            info.hwndFocus.0 as usize,
            pid,
            tid,
        ))
    }

    #[cfg(not(windows))]
    pub fn current() -> Option<Self> {
        None
    }
}

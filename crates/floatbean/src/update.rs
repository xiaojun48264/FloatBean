//! Asynchronous software updater wired to GitHub Releases (`xiaojun48264/FloatBean`).
//!
//! All network calls run on a background worker thread with single-flight protection and
//! explicit cancellation. Installers are verified against `SHA256SUMS.txt` immediately after
//! download and verified under a write/delete/rename-denying file lock right before launching
//! Inno Setup; the lock remains held until FloatBean exits.

use std::any::Any;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

use fb_core::{
    CURRENT_APP_VERSION, GITHUB_LATEST_RELEASE_URL, UpdateAction, UpdateRelease, UpdateStatus,
    is_newer_version, parse_github_release_json, parse_sha256sums, sha256_reader_cancelable,
    verify_sha256_hex,
};
use fb_ui::DesktopWake;

const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;
const MAX_CHECKSUMS_BYTES: usize = 256 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(60);
const PROGRESS_STEP_BYTES: u64 = 128 * 1024;
#[cfg_attr(test, allow(dead_code))]
const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(3);

type InstallerLockToken = Box<dyn Any + Send>;

pub(crate) trait UpdateTransport: Send + Sync + 'static {
    fn get_text(&self, url: &str, max_bytes: usize, cancel: &AtomicBool) -> Result<String, String>;

    fn download_file(
        &self,
        url: &str,
        dest: &Path,
        expected_size: u64,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<u64, String>;

    fn updates_dir(&self) -> Option<PathBuf>;

    fn verify_and_launch_installer(
        &self,
        installer_path: &Path,
        expected_sha256: &str,
    ) -> Result<InstallerLockToken, String>;
}

#[cfg(windows)]
struct WindowsUpdateTransport;

#[cfg(windows)]
impl UpdateTransport for WindowsUpdateTransport {
    fn get_text(&self, url: &str, max_bytes: usize, cancel: &AtomicBool) -> Result<String, String> {
        fb_win::update::http_get_text(url, max_bytes, cancel)
    }

    fn download_file(
        &self,
        url: &str,
        dest: &Path,
        expected_size: u64,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<u64, String> {
        fb_win::update::http_download_file(url, dest, expected_size, cancel, |done, total| {
            on_progress(done, total);
        })
    }

    fn updates_dir(&self) -> Option<PathBuf> {
        fb_win::update::updates_dir()
    }

    fn verify_and_launch_installer(
        &self,
        installer_path: &Path,
        expected_sha256: &str,
    ) -> Result<InstallerLockToken, String> {
        let lock = fb_win::update::verify_and_launch_installer(installer_path, expected_sha256)?;
        Ok(Box::new(lock))
    }
}

#[cfg(not(windows))]
struct UnsupportedUpdateTransport;

#[cfg(not(windows))]
impl UpdateTransport for UnsupportedUpdateTransport {
    fn get_text(&self, _: &str, _: usize, _: &AtomicBool) -> Result<String, String> {
        Err("当前平台暂不支持自动更新".to_owned())
    }

    fn download_file(
        &self,
        _: &str,
        _: &Path,
        _: u64,
        _: &AtomicBool,
        _: &mut dyn FnMut(u64, u64),
    ) -> Result<u64, String> {
        Err("当前平台暂不支持自动更新".to_owned())
    }

    fn updates_dir(&self) -> Option<PathBuf> {
        None
    }

    fn verify_and_launch_installer(&self, _: &Path, _: &str) -> Result<InstallerLockToken, String> {
        Err("当前平台暂不支持自动更新".to_owned())
    }
}

fn sha256_file_regular(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Option<String>, std::io::Error> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut file = File::open(path)?;
    sha256_reader_cancelable(&mut file, || {
        cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InFlightOp {
    Check { silent: bool },
    Download,
    Install,
}

struct UpdateShared {
    status: UpdateStatus,
    dirty: bool,
    exit_requested: bool,
    in_flight: Option<InFlightOp>,
    auto_check_enabled: bool,
    shutdown: bool,
    startup_scheduled: bool,
    cancel: Arc<AtomicBool>,
    launched_lock: Option<InstallerLockToken>,
}

impl Default for UpdateShared {
    fn default() -> Self {
        Self {
            status: UpdateStatus::Idle,
            dirty: false,
            exit_requested: false,
            in_flight: None,
            auto_check_enabled: true,
            shutdown: false,
            startup_scheduled: false,
            cancel: Arc::new(AtomicBool::new(false)),
            launched_lock: None,
        }
    }
}

impl UpdateShared {
    fn set_idle_status(&mut self, status: UpdateStatus) {
        self.status = status;
        self.in_flight = None;
        self.dirty = true;
    }

    fn begin_check(&mut self, silent: bool) -> CheckTransition {
        if self.shutdown {
            return CheckTransition::Ignored;
        }
        if let Some(op) = self.in_flight {
            if !silent && matches!(op, InFlightOp::Check { silent: true }) {
                self.in_flight = Some(InFlightOp::Check { silent: false });
                self.status = UpdateStatus::Checking;
                self.dirty = true;
                return CheckTransition::UpgradedToInteractive;
            }
            return CheckTransition::Ignored;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.in_flight = Some(InFlightOp::Check { silent });
        self.cancel = Arc::clone(&cancel);
        if !silent {
            self.status = UpdateStatus::Checking;
            self.dirty = true;
        }
        CheckTransition::Started(cancel)
    }

    fn finish_check(
        &mut self,
        outcome: Result<Option<UpdateRelease>, String>,
        current_version: String,
    ) -> bool {
        let silent = matches!(self.in_flight, Some(InFlightOp::Check { silent: true }));
        self.in_flight = None;
        let next_status = match outcome {
            Ok(Some(release)) => UpdateStatus::Available { release },
            Ok(None) => {
                if silent {
                    UpdateStatus::Idle
                } else {
                    UpdateStatus::UpToDate { current_version }
                }
            }
            Err(message) => {
                if silent {
                    UpdateStatus::Idle
                } else {
                    UpdateStatus::Failed {
                        message,
                        release: None,
                    }
                }
            }
        };
        let notify = !silent || matches!(next_status, UpdateStatus::Available { .. });
        self.status = next_status;
        if notify {
            self.dirty = true;
        }
        notify
    }

    fn begin_download(&mut self) -> Option<(UpdateRelease, Arc<AtomicBool>)> {
        if self.in_flight.is_some() || self.shutdown {
            return None;
        }
        let release = match &self.status {
            UpdateStatus::Available { release } => release.clone(),
            UpdateStatus::Failed {
                release: Some(release),
                ..
            } => release.clone(),
            _ => return None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.in_flight = Some(InFlightOp::Download);
        self.cancel = Arc::clone(&cancel);
        self.status = UpdateStatus::Downloading {
            release: release.clone(),
            downloaded_bytes: 0,
            total_bytes: release.setup_size,
        };
        self.dirty = true;
        Some((release, cancel))
    }

    fn begin_install(&mut self) -> Option<(UpdateRelease, PathBuf, String)> {
        if self.in_flight.is_some() || self.shutdown {
            return None;
        }
        let UpdateStatus::ReadyToInstall {
            release,
            installer_path,
            sha256,
        } = &self.status
        else {
            return None;
        };
        let result = (release.clone(), installer_path.clone(), sha256.clone());
        self.in_flight = Some(InFlightOp::Install);
        self.status = UpdateStatus::Installing {
            release: result.0.clone(),
        };
        self.dirty = true;
        Some(result)
    }
}

enum CheckTransition {
    Started(Arc<AtomicBool>),
    UpgradedToInteractive,
    Ignored,
}

struct UpdateContext {
    shared: Mutex<UpdateShared>,
    startup_cv: Condvar,
    wake: Arc<Mutex<Option<DesktopWake>>>,
    transport: Arc<dyn UpdateTransport>,
    current_version: String,
    release_url: String,
}

impl UpdateContext {
    fn notify_wake(&self) {
        if let Some(callback) = self.wake.lock().unwrap().clone() {
            callback();
        }
    }

    fn set_status(&self, status: UpdateStatus) {
        self.shared.lock().unwrap().set_idle_status(status);
        self.notify_wake();
    }
}

pub(crate) struct UpdateManager {
    ctx: Arc<UpdateContext>,
}

impl Drop for UpdateManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl UpdateManager {
    pub(crate) fn new(wake: Arc<Mutex<Option<DesktopWake>>>) -> Self {
        #[cfg(windows)]
        let transport: Arc<dyn UpdateTransport> = Arc::new(WindowsUpdateTransport);
        #[cfg(not(windows))]
        let transport: Arc<dyn UpdateTransport> = Arc::new(UnsupportedUpdateTransport);
        Self::with_transport(
            wake,
            transport,
            CURRENT_APP_VERSION.to_owned(),
            GITHUB_LATEST_RELEASE_URL.to_owned(),
        )
    }

    pub(crate) fn with_transport(
        wake: Arc<Mutex<Option<DesktopWake>>>,
        transport: Arc<dyn UpdateTransport>,
        current_version: String,
        release_url: String,
    ) -> Self {
        Self {
            ctx: Arc::new(UpdateContext {
                shared: Mutex::new(UpdateShared::default()),
                startup_cv: Condvar::new(),
                wake,
                transport,
                current_version,
                release_url,
            }),
        }
    }

    pub(crate) fn set_auto_check_enabled(&self, enabled: bool) {
        let mut guard = self.ctx.shared.lock().unwrap();
        guard.auto_check_enabled = enabled;
        if !enabled {
            self.ctx.startup_cv.notify_all();
        }
    }

    pub(crate) fn shutdown(&self) {
        let cancel = {
            let mut guard = self.ctx.shared.lock().unwrap();
            guard.shutdown = true;
            Arc::clone(&guard.cancel)
        };
        cancel.store(true, Ordering::Release);
        self.ctx.startup_cv.notify_all();
    }

    pub(crate) fn status(&self) -> UpdateStatus {
        self.ctx.shared.lock().unwrap().status.clone()
    }

    pub(crate) fn take_status(&self) -> Option<UpdateStatus> {
        let mut guard = self.ctx.shared.lock().unwrap();
        if guard.dirty {
            guard.dirty = false;
            Some(guard.status.clone())
        } else {
            None
        }
    }

    pub(crate) fn take_exit_requested(&self) -> bool {
        let mut guard = self.ctx.shared.lock().unwrap();
        std::mem::take(&mut guard.exit_requested)
    }

    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn schedule_startup_check(&self) {
        self.schedule_startup_check_after(STARTUP_CHECK_DELAY);
    }

    fn schedule_startup_check_after(&self, delay: Duration) {
        {
            let mut guard = self.ctx.shared.lock().unwrap();
            if guard.startup_scheduled
                || guard.in_flight.is_some()
                || !guard.auto_check_enabled
                || guard.shutdown
            {
                return;
            }
            guard.startup_scheduled = true;
        }
        self.spawn_check_worker("floatbean-update-startup", None, Some(delay));
    }

    pub(crate) fn dispatch(&self, action: UpdateAction) {
        match action {
            UpdateAction::Check { silent } => self.start_check(silent),
            UpdateAction::Download => self.start_download(),
            UpdateAction::Cancel => {
                let cancel = Arc::clone(&self.ctx.shared.lock().unwrap().cancel);
                cancel.store(true, Ordering::Release);
            }
            UpdateAction::Install => self.start_install(),
        }
    }

    fn start_check(&self, silent: bool) {
        let transition = self.ctx.shared.lock().unwrap().begin_check(silent);
        match transition {
            CheckTransition::Started(cancel) => {
                if !silent {
                    self.ctx.notify_wake();
                }
                self.spawn_check_worker("floatbean-update-check", Some(cancel), None);
            }
            CheckTransition::UpgradedToInteractive => {
                self.ctx.notify_wake();
            }
            CheckTransition::Ignored => {}
        }
    }

    fn spawn_check_worker(
        &self,
        thread_name: &str,
        immediate_cancel: Option<Arc<AtomicBool>>,
        delay: Option<Duration>,
    ) {
        let ctx = Arc::clone(&self.ctx);
        let is_immediate = immediate_cancel.is_some();
        if thread::Builder::new()
            .name(thread_name.to_owned())
            .spawn(move || {
                let cancel = if let Some(cancel) = immediate_cancel {
                    cancel
                } else {
                    let wait = delay.unwrap_or(Duration::ZERO);
                    let deadline = Instant::now() + wait;
                    let mut guard = ctx.shared.lock().unwrap();
                    loop {
                        if guard.shutdown || !guard.auto_check_enabled {
                            return;
                        }
                        let Some(remaining) = deadline.checked_duration_since(Instant::now())
                        else {
                            break;
                        };
                        let (next_guard, timeout) =
                            ctx.startup_cv.wait_timeout(guard, remaining).unwrap();
                        guard = next_guard;
                        if timeout.timed_out() {
                            break;
                        }
                    }
                    if !guard.auto_check_enabled || !matches!(guard.status, UpdateStatus::Idle) {
                        return;
                    }
                    match guard.begin_check(true) {
                        CheckTransition::Started(cancel) => cancel,
                        CheckTransition::UpgradedToInteractive | CheckTransition::Ignored => return,
                    }
                };
                run_check(&ctx, &cancel);
            })
            .is_err()
        {
            if is_immediate {
                let should_notify = self.ctx.shared.lock().unwrap().finish_check(
                    Err("无法启动更新检查线程，请重试".to_owned()),
                    self.ctx.current_version.clone(),
                );
                if should_notify {
                    self.ctx.notify_wake();
                }
            } else {
                self.ctx.shared.lock().unwrap().startup_scheduled = false;
            }
        }
    }

    fn start_download(&self) {
        let Some((release, cancel)) = self.ctx.shared.lock().unwrap().begin_download() else {
            return;
        };
        self.ctx.notify_wake();

        let ctx = Arc::clone(&self.ctx);
        let fallback_release = release.clone();
        if thread::Builder::new()
            .name("floatbean-update-download".to_owned())
            .spawn(move || run_download(&ctx, release, &cancel))
            .is_err()
        {
            self.ctx.set_status(UpdateStatus::Failed {
                message: "无法启动更新下载线程，请重试".to_owned(),
                release: Some(fallback_release),
            });
        }
    }

    fn start_install(&self) {
        let Some((release, installer_path, expected_sha)) =
            self.ctx.shared.lock().unwrap().begin_install()
        else {
            return;
        };
        self.ctx.notify_wake();

        let ctx = Arc::clone(&self.ctx);
        let fallback_release = release.clone();
        if thread::Builder::new()
            .name("floatbean-update-install".to_owned())
            .spawn(move || {
                if ctx.shared.lock().unwrap().shutdown {
                    return;
                }
                match ctx
                    .transport
                    .verify_and_launch_installer(&installer_path, &expected_sha)
                {
                    Ok(lock_token) => {
                        {
                            let mut guard = ctx.shared.lock().unwrap();
                            guard.launched_lock = Some(lock_token);
                            guard.dirty = true;
                            guard.exit_requested = true;
                            guard.in_flight = None;
                        }
                        ctx.notify_wake();
                    }
                    Err(message) => {
                        ctx.set_status(UpdateStatus::Failed {
                            message,
                            release: Some(release),
                        });
                    }
                }
            })
            .is_err()
        {
            self.ctx.set_status(UpdateStatus::Failed {
                message: "无法启动安装调度线程，请重试".to_owned(),
                release: Some(fallback_release),
            });
        }
    }
}

fn run_check(ctx: &UpdateContext, cancel: &AtomicBool) {
    let outcome = (|| -> Result<Option<UpdateRelease>, String> {
        let body = ctx
            .transport
            .get_text(&ctx.release_url, MAX_METADATA_BYTES, cancel)?;
        let release = parse_github_release_json(&body).map_err(|e| e.to_string())?;
        if is_newer_version(&ctx.current_version, &release.version).map_err(|e| e.to_string())? {
            Ok(Some(release))
        } else {
            Ok(None)
        }
    })();

    let should_notify = ctx
        .shared
        .lock()
        .unwrap()
        .finish_check(outcome, ctx.current_version.clone());
    if should_notify {
        ctx.notify_wake();
    }
}

enum DownloadOutcome {
    Cancelled,
    Failed(String),
}

fn map_download_err(cancel: &AtomicBool, msg: String) -> DownloadOutcome {
    if cancel.load(Ordering::Acquire) {
        DownloadOutcome::Cancelled
    } else {
        DownloadOutcome::Failed(msg)
    }
}

fn run_download(ctx: &Arc<UpdateContext>, release: UpdateRelease, cancel: &Arc<AtomicBool>) {
    let Some(base_dir) = ctx.transport.updates_dir() else {
        ctx.set_status(UpdateStatus::Failed {
            message: "无法定位本地更新缓存目录".to_owned(),
            release: Some(release),
        });
        return;
    };
    let dest = base_dir.join(&release.version).join(&release.setup_name);

    let outcome: Result<String, DownloadOutcome> = (|| {
        let checksums_text = ctx
            .transport
            .get_text(&release.checksums_url, MAX_CHECKSUMS_BYTES, cancel)
            .map_err(|msg| map_download_err(cancel, msg))?;

        let expected_sha = parse_sha256sums(&checksums_text, &release.setup_name)
            .map_err(|err| DownloadOutcome::Failed(err.to_string()))?;

        // Reuse an already-downloaded regular installer only if its SHA-256 already matches;
        // otherwise remove any damaged cached file before redownloading.
        let cached_valid = match sha256_file_regular(&dest, Some(cancel)) {
            Ok(Some(actual)) if verify_sha256_hex(&expected_sha, &actual).is_ok() => true,
            Ok(None) => return Err(DownloadOutcome::Cancelled),
            _ => {
                let _ = fs::remove_file(&dest);
                false
            }
        };

        if !cached_valid {
            let mut last_emit = Instant::now() - PROGRESS_INTERVAL;
            let mut last_bytes: u64 = 0;
            let ctx_prog = Arc::clone(ctx);
            let cancel_prog = Arc::clone(cancel);
            let rel_prog = release.clone();
            let mut on_progress = move |downloaded: u64, total: u64| {
                if cancel_prog.load(Ordering::Acquire) {
                    return;
                }
                let now = Instant::now();
                if downloaded == 0
                    || (total > 0 && downloaded >= total)
                    || now.duration_since(last_emit) >= PROGRESS_INTERVAL
                    || downloaded.saturating_sub(last_bytes) >= PROGRESS_STEP_BYTES
                {
                    last_emit = now;
                    last_bytes = downloaded;
                    {
                        let mut guard = ctx_prog.shared.lock().unwrap();
                        if guard.in_flight != Some(InFlightOp::Download) {
                            return;
                        }
                        guard.status = UpdateStatus::Downloading {
                            release: rel_prog.clone(),
                            downloaded_bytes: downloaded,
                            total_bytes: total,
                        };
                        guard.dirty = true;
                    }
                    ctx_prog.notify_wake();
                }
            };

            ctx.transport
                .download_file(
                    &release.setup_url,
                    &dest,
                    release.setup_size,
                    cancel,
                    &mut on_progress,
                )
                .map_err(|msg| map_download_err(cancel, msg))?;
        }

        if cancel.load(Ordering::Acquire) {
            return Err(DownloadOutcome::Cancelled);
        }

        {
            let mut guard = ctx.shared.lock().unwrap();
            guard.status = UpdateStatus::Verifying {
                release: release.clone(),
            };
            guard.dirty = true;
        }
        ctx.notify_wake();

        let actual_sha = match sha256_file_regular(&dest, Some(cancel)) {
            Ok(Some(hash)) => hash,
            Ok(None) => return Err(DownloadOutcome::Cancelled),
            Err(err) => {
                return Err(DownloadOutcome::Failed(format!(
                    "读取安装包校验失败：{err}"
                )));
            }
        };

        verify_sha256_hex(&expected_sha, &actual_sha)
            .map_err(|err| DownloadOutcome::Failed(err.to_string()))?;

        if cancel.load(Ordering::Acquire) {
            return Err(DownloadOutcome::Cancelled);
        }
        Ok(expected_sha)
    })();

    match outcome {
        Ok(expected_sha) => {
            cleanup_stale_updates(&base_dir, &release.version);
            ctx.set_status(UpdateStatus::ReadyToInstall {
                release,
                installer_path: dest,
                sha256: expected_sha,
            });
        }
        Err(DownloadOutcome::Cancelled) => {
            let _ = fs::remove_file(&dest);
            ctx.set_status(UpdateStatus::Available { release });
        }
        Err(DownloadOutcome::Failed(message)) => {
            let _ = fs::remove_file(&dest);
            ctx.set_status(UpdateStatus::Failed {
                message,
                release: Some(release),
            });
        }
    }
}

fn cleanup_stale_updates(base_dir: &Path, keep_version: &str) {
    let Ok(entries) = fs::read_dir(base_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if entry
            .file_type()
            .is_ok_and(|ft| ft.is_dir() && !ft.is_symlink())
            && name.to_string_lossy() != keep_version
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    // Remove any leftover temporary `.part` or `ready-*.flag` files in the active version dir.
    let Ok(ver_entries) = fs::read_dir(base_dir.join(keep_version)) else {
        return;
    };
    for entry in ver_entries.flatten() {
        if entry.file_type().is_ok_and(|ft| ft.is_file()) {
            let name = entry.file_name();
            let lower = name.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".part")
                || (lower.starts_with("ready-")
                    && (lower.ends_with(".flag") || lower.ends_with(".abort")))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_core::sha256_hex;
    use std::sync::atomic::AtomicUsize;

    struct FakeTransport {
        dir: PathBuf,
        release_json: Result<String, String>,
        checksums: Result<String, String>,
        payload: Vec<u8>,
        fail_download: Option<String>,
        check_delay: Duration,
        check_calls: AtomicUsize,
        launched: Mutex<Vec<PathBuf>>,
    }

    impl FakeTransport {
        fn new(
            dir: PathBuf,
            release_json: Result<String, String>,
            checksums: Result<String, String>,
            payload: Vec<u8>,
        ) -> Self {
            Self {
                dir,
                release_json,
                checksums,
                payload,
                fail_download: None,
                check_delay: Duration::ZERO,
                check_calls: AtomicUsize::new(0),
                launched: Mutex::new(Vec::new()),
            }
        }
    }

    impl UpdateTransport for FakeTransport {
        fn get_text(
            &self,
            url: &str,
            _max_bytes: usize,
            cancel: &AtomicBool,
        ) -> Result<String, String> {
            if !url.ends_with("SHA256SUMS.txt") {
                self.check_calls.fetch_add(1, Ordering::AcqRel);
                if !self.check_delay.is_zero() {
                    thread::sleep(self.check_delay);
                }
            }
            if cancel.load(Ordering::Acquire) {
                return Err("已取消更新".into());
            }
            if url.ends_with("SHA256SUMS.txt") {
                self.checksums.clone()
            } else {
                self.release_json.clone()
            }
        }

        fn download_file(
            &self,
            _url: &str,
            dest: &Path,
            _expected_size: u64,
            cancel: &AtomicBool,
            on_progress: &mut dyn FnMut(u64, u64),
        ) -> Result<u64, String> {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消下载".into());
            }
            if let Some(err) = &self.fail_download {
                return Err(err.clone());
            }
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::write(dest, &self.payload).unwrap();
            let len = self.payload.len() as u64;
            on_progress(len, len);
            Ok(len)
        }

        fn updates_dir(&self) -> Option<PathBuf> {
            Some(self.dir.clone())
        }

        fn verify_and_launch_installer(
            &self,
            installer_path: &Path,
            expected_sha256: &str,
        ) -> Result<InstallerLockToken, String> {
            let actual = match sha256_file_regular(installer_path, None) {
                Ok(Some(h)) => h,
                _ => {
                    let _ = fs::remove_file(installer_path);
                    return Err("安装包已失效，请重新下载".into());
                }
            };
            if let Err(err) = verify_sha256_hex(expected_sha256, &actual) {
                let _ = fs::remove_file(installer_path);
                return Err(err.to_string());
            }
            self.launched
                .lock()
                .unwrap()
                .push(installer_path.to_path_buf());
            Ok(Box::new(()))
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "floatbean-update-{name}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait_idle(manager: &UpdateManager) -> UpdateStatus {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let busy = manager.ctx.shared.lock().unwrap().in_flight.is_some();
            if !busy {
                return manager.status();
            }
            assert!(Instant::now() < deadline, "update worker timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn sample_release_json(version: &str, size: usize) -> String {
        format!(
            r#"{{"tag_name":"v{version}","draft":false,"prerelease":false,"body":"- 修复若干问题","assets":[{{"name":"floatbean-{version}-windows-x64-setup.exe","size":{size},"browser_download_url":"https://github.com/xiaojun48264/FloatBean/releases/download/v{version}/floatbean-{version}-windows-x64-setup.exe"}},{{"name":"SHA256SUMS.txt","size":128,"browser_download_url":"https://github.com/xiaojun48264/FloatBean/releases/download/v{version}/SHA256SUMS.txt"}}]}}"#
        )
    }

    #[test]
    fn full_update_lifecycle_verifies_sha256_launches_installer_and_requests_exit() {
        let dir = temp_dir("lifecycle");
        let payload = b"verified-inno-setup-binary-payload".to_vec();
        let hash = sha256_hex(&payload);
        let transport = Arc::new(FakeTransport::new(
            dir.clone(),
            Ok(sample_release_json("0.2.0", payload.len())),
            Ok(format!("{hash}  floatbean-0.2.0-windows-x64-setup.exe\n")),
            payload,
        ));
        let manager = UpdateManager::with_transport(
            Arc::new(Mutex::new(None)),
            transport.clone(),
            "0.1.0".into(),
            GITHUB_LATEST_RELEASE_URL.into(),
        );

        manager.dispatch(UpdateAction::Check { silent: false });
        assert!(matches!(
            wait_idle(&manager),
            UpdateStatus::Available { ref release } if release.version == "0.2.0"
        ));

        manager.dispatch(UpdateAction::Download);
        assert!(matches!(
            wait_idle(&manager),
            UpdateStatus::ReadyToInstall { ref sha256, .. } if sha256 == &hash
        ));

        manager.dispatch(UpdateAction::Install);
        assert!(matches!(
            wait_idle(&manager),
            UpdateStatus::Installing { .. }
        ));
        assert!(manager.take_exit_requested());
        assert_eq!(transport.launched.lock().unwrap().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tampered_download_is_rejected_and_removed_before_install() {
        let dir = temp_dir("tampered");
        let payload = b"corrupted-binary".to_vec();
        let wrong_hash = "0".repeat(64);
        let transport = Arc::new(FakeTransport::new(
            dir.clone(),
            Ok(sample_release_json("0.2.0", payload.len())),
            Ok(format!(
                "{wrong_hash}  floatbean-0.2.0-windows-x64-setup.exe\n"
            )),
            payload,
        ));
        let manager = UpdateManager::with_transport(
            Arc::new(Mutex::new(None)),
            transport.clone(),
            "0.1.0".into(),
            GITHUB_LATEST_RELEASE_URL.into(),
        );

        manager.dispatch(UpdateAction::Check { silent: false });
        assert!(matches!(
            wait_idle(&manager),
            UpdateStatus::Available { .. }
        ));

        manager.dispatch(UpdateAction::Download);
        assert!(matches!(wait_idle(&manager), UpdateStatus::Failed { .. }));
        assert!(
            !dir.join("0.2.0")
                .join("floatbean-0.2.0-windows-x64-setup.exe")
                .exists(),
            "tampered installer must be removed"
        );
        assert!(transport.launched.lock().unwrap().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_cached_installer_is_removed_even_if_redownload_fails() {
        let dir = temp_dir("damaged-cache");
        let payload = b"good-binary".to_vec();
        let good_hash = sha256_hex(&payload);
        let cached = dir
            .join("0.2.0")
            .join("floatbean-0.2.0-windows-x64-setup.exe");
        fs::create_dir_all(cached.parent().unwrap()).unwrap();
        fs::write(&cached, b"stale-corrupted-cache").unwrap();

        let mut transport = FakeTransport::new(
            dir.clone(),
            Ok(sample_release_json("0.2.0", payload.len())),
            Ok(format!(
                "{good_hash}  floatbean-0.2.0-windows-x64-setup.exe\n"
            )),
            payload,
        );
        transport.fail_download = Some("网络中断".into());
        let manager = UpdateManager::with_transport(
            Arc::new(Mutex::new(None)),
            Arc::new(transport),
            "0.1.0".into(),
            GITHUB_LATEST_RELEASE_URL.into(),
        );

        manager.dispatch(UpdateAction::Check { silent: false });
        assert!(matches!(
            wait_idle(&manager),
            UpdateStatus::Available { .. }
        ));

        manager.dispatch(UpdateAction::Download);
        assert!(matches!(wait_idle(&manager), UpdateStatus::Failed { .. }));
        assert!(
            !cached.exists(),
            "damaged cached installer must be deleted before failed redownload"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn silent_startup_check_stays_idle_when_offline_or_up_to_date() {
        let dir = temp_dir("silent");
        let transport = Arc::new(FakeTransport::new(
            dir.clone(),
            Err("网络连接失败".into()),
            Ok(String::new()),
            Vec::new(),
        ));
        let manager = UpdateManager::with_transport(
            Arc::new(Mutex::new(None)),
            transport,
            "0.1.0".into(),
            GITHUB_LATEST_RELEASE_URL.into(),
        );

        manager.dispatch(UpdateAction::Check { silent: true });
        assert_eq!(wait_idle(&manager), UpdateStatus::Idle);
        assert!(manager.take_status().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_check_upgrades_in_flight_silent_check_to_interactive() {
        let dir = temp_dir("upgrade-silent");
        let mut transport = FakeTransport::new(
            dir.clone(),
            Ok(sample_release_json("0.1.0", 16)),
            Ok(String::new()),
            Vec::new(),
        );
        transport.check_delay = Duration::from_millis(80);
        let transport = Arc::new(transport);
        let manager = UpdateManager::with_transport(
            Arc::new(Mutex::new(None)),
            transport.clone(),
            "0.1.0".into(),
            GITHUB_LATEST_RELEASE_URL.into(),
        );

        manager.dispatch(UpdateAction::Check { silent: true });
        assert_eq!(manager.status(), UpdateStatus::Idle);

        manager.dispatch(UpdateAction::Check { silent: false });
        assert_eq!(manager.status(), UpdateStatus::Checking);
        assert_eq!(
            wait_idle(&manager),
            UpdateStatus::UpToDate {
                current_version: "0.1.0".into()
            }
        );
        assert_eq!(transport.check_calls.load(Ordering::Acquire), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabling_auto_check_during_startup_delay_skips_network_request() {
        let dir = temp_dir("skip-startup");
        let transport = Arc::new(FakeTransport::new(
            dir.clone(),
            Ok(sample_release_json("0.2.0", 16)),
            Ok(String::new()),
            Vec::new(),
        ));
        let manager = UpdateManager::with_transport(
            Arc::new(Mutex::new(None)),
            transport.clone(),
            "0.1.0".into(),
            GITHUB_LATEST_RELEASE_URL.into(),
        );

        manager.schedule_startup_check_after(Duration::from_millis(120));
        manager.set_auto_check_enabled(false);
        thread::sleep(Duration::from_millis(160));
        assert_eq!(transport.check_calls.load(Ordering::Acquire), 0);
        assert_eq!(manager.status(), UpdateStatus::Idle);

        let _ = fs::remove_dir_all(&dir);
    }
}

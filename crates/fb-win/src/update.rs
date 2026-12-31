//! Windows WinHTTP HTTPS client for GitHub Releases metadata/download and TOCTOU-hardened
//! Inno Setup installer verification & launch.
//!
//! All requests enforce HTTPS (port 443) on the `fb_core::validate_update_url` GitHub host and
//! repository allowlist, including every HTTP redirect target. Each WinHTTP handle is exclusively
//! owned by the worker thread (zero cross-thread close / handle-reuse race). Downloads enforce a
//! hard size ceiling, stream to a symlink-safe `.part` file, verify `Content-Length` completeness,
//! and commit atomically through `publish_file` (`MoveFileExW`). Before launching the installer,
//! the file is opened with `FILE_SHARE_READ` only, verified as a non-reparse regular file, hashed
//! via `fb_core::sha256_reader_cancelable`, spawned from its normalized handle path, and kept
//! write/delete/rename-locked until FloatBean exits.

use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use fb_core::{
    CURRENT_APP_VERSION, sha256_reader_cancelable, validate_update_url, verify_sha256_hex,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError, HANDLE};
use windows::Win32::Networking::WinHttp::{
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_FLAG_REFRESH,
    WINHTTP_FLAG_SECURE, WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED, FILE_SHARE_READ,
    GetFileInformationByHandle, GetFinalPathNameByHandleW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

const MAX_REDIRECTS: usize = 5;
const CHUNK_BYTES: usize = 64 * 1024;
const MAX_URL_UTF16_LEN: usize = 16 * 1024;
const MAX_HEADER_BYTES: usize = 32 * 1024;
const MAX_FINAL_PATH_UTF16_LEN: usize = 32 * 1024;
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;

pub fn updates_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|base| base.is_absolute())
        .map(|base| base.join("FloatBean").join("updates"))
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct ValidatedResponse {
    // Field order guarantees request closes before connect, and connect before session.
    request: WinHttpHandle,
    _connect: WinHttpHandle,
    _session: WinHttpHandle,
    content_len: Option<u64>,
}

struct ParsedUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

fn map_cancel_err(cancel: &AtomicBool, cancel_msg: &str, err_msg: &str) -> String {
    if cancel.load(Ordering::Acquire) {
        cancel_msg.to_owned()
    } else {
        err_msg.to_owned()
    }
}

fn parse_https_url(url: &str) -> Result<ParsedUrl, String> {
    validate_update_url(url).map_err(|e| e.to_string())?;
    let wide: Vec<u16> = url.encode_utf16().collect();
    if wide.len() > MAX_URL_UTF16_LEN {
        return Err("更新地址超出安全长度限制".to_owned());
    }
    let cap = (wide.len() + 1).max(256);
    let mut host_buf = vec![0u16; cap];
    let mut path_buf = vec![0u16; cap];
    let mut extra_buf = vec![0u16; cap];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        lpszExtraInfo: PWSTR(extra_buf.as_mut_ptr()),
        dwExtraInfoLength: extra_buf.len() as u32,
        ..Default::default()
    };
    unsafe {
        WinHttpCrackUrl(&wide, 0, &mut comps).map_err(|_| "更新地址解析失败".to_owned())?;
    }
    if comps.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS
        || comps.nPort != 443
        || comps.dwUserNameLength != 0
        || comps.dwPasswordLength != 0
    {
        return Err("拒绝访问不受信任的更新协议或端口".to_owned());
    }
    let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
    let path = String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize]);
    let extra_raw = String::from_utf16_lossy(&extra_buf[..comps.dwExtraInfoLength as usize]);
    // Strip any `#fragment` so it is never sent on the HTTP request line.
    let extra = extra_raw.split('#').next().unwrap_or("");
    let mut path_and_query = if path.is_empty() {
        "/".to_owned()
    } else {
        path
    };
    path_and_query.push_str(extra);
    // Re-validate the WinHTTP-cracked components against the host and repo allowlist.
    validate_update_url(&format!("https://{host}{path_and_query}")).map_err(|e| e.to_string())?;
    Ok(ParsedUrl {
        host,
        port: comps.nPort,
        path_and_query,
    })
}

fn resolve_redirect_location(current_host: &str, location: &str) -> Result<String, String> {
    let trimmed = location.trim();
    if trimmed.is_empty() {
        return Err("更新重定向缺少目标地址".to_owned());
    }
    let resolved = if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        format!("https://{current_host}{trimmed}")
    } else {
        trimmed.to_owned()
    };
    validate_update_url(&resolved).map_err(|e| e.to_string())?;
    Ok(resolved)
}

fn open_session() -> Result<WinHttpHandle, String> {
    let agent = HSTRING::from(format!("FloatBean/{CURRENT_APP_VERSION}"));
    let raw = unsafe {
        let automatic = WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if !automatic.is_null() {
            automatic
        } else {
            WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        }
    };
    if raw.is_null() {
        return Err("无法初始化 Windows 网络组件".to_owned());
    }
    let session = WinHttpHandle(raw);
    unsafe {
        WinHttpSetTimeouts(session.0, 5_000, 5_000, 10_000, 10_000)
            .map_err(|_| "无法配置更新网络超时参数".to_owned())?;
    }
    Ok(session)
}

fn query_status_code(request: *mut c_void) -> Result<u32, String> {
    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|_| "无法读取服务器响应状态".to_owned())?;
    }
    Ok(status)
}

fn query_header_text(request: *mut c_void, query: u32) -> Option<String> {
    let mut byte_len: u32 = 0;
    let probe = unsafe {
        WinHttpQueryHeaders(
            request,
            query,
            PCWSTR::null(),
            None,
            &mut byte_len,
            std::ptr::null_mut(),
        )
    };
    if probe.is_ok() {
        return None;
    }
    let err = unsafe { GetLastError() };
    if err != ERROR_INSUFFICIENT_BUFFER || byte_len == 0 || (byte_len as usize) > MAX_HEADER_BYTES {
        return None;
    }
    let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
    let mut actual_bytes = (buf.len() * 2) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            query,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut actual_bytes,
            std::ptr::null_mut(),
        )
        .is_ok()
    };
    if !ok || actual_bytes == 0 {
        return None;
    }
    let chars = ((actual_bytes as usize) / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..chars]);
    let trimmed = text.trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn query_content_length(request: *mut c_void) -> Option<u64> {
    query_header_text(request, WINHTTP_QUERY_CONTENT_LENGTH)?
        .parse::<u64>()
        .ok()
}

fn query_location(request: *mut c_void) -> Option<String> {
    query_header_text(request, WINHTTP_QUERY_LOCATION)
}

fn map_http_error(status: u32) -> String {
    match status {
        403 | 429 => "GitHub 请求频率受限，请稍后再试".to_owned(),
        404 => "尚未找到已发布的更新版本".to_owned(),
        500..=599 => format!("更新服务器暂时不可用（HTTP {status}）"),
        _ => format!("更新请求失败（HTTP {status}）"),
    }
}

/// Opens an HTTPS GET request, manually validating and following up to `MAX_REDIRECTS` redirects.
fn open_validated_response(
    initial_url: &str,
    cancel: &AtomicBool,
) -> Result<ValidatedResponse, String> {
    let session = open_session()?;
    let mut current_url = initial_url.to_owned();

    for _ in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消更新".to_owned());
        }
        let parsed = parse_https_url(&current_url)?;
        let host_w = HSTRING::from(parsed.host.as_str());
        let connect_raw = unsafe { WinHttpConnect(session.0, &host_w, parsed.port, 0) };
        if connect_raw.is_null() {
            return Err("无法连接到 GitHub 更新服务器".to_owned());
        }
        let connect = WinHttpHandle(connect_raw);

        let verb_w = HSTRING::from("GET");
        let path_w = HSTRING::from(parsed.path_and_query.as_str());
        let req_raw = unsafe {
            WinHttpOpenRequest(
                connect.0,
                &verb_w,
                &path_w,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
            )
        };
        if req_raw.is_null() {
            return Err("无法创建 HTTPS 更新请求".to_owned());
        }
        let request = WinHttpHandle(req_raw);

        // Disable automatic redirects so every redirect Location is validated against the allowlist.
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        unsafe {
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&policy.to_ne_bytes()),
            )
            .map_err(|_| "无法启用安全的重定向校验策略".to_owned())?;
        }

        if parsed.host.eq_ignore_ascii_case("api.github.com") {
            let headers: Vec<u16> =
                "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
                    .encode_utf16()
                    .collect();
            unsafe {
                WinHttpAddRequestHeaders(
                    request.0,
                    &headers,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
                .map_err(|_| "无法设置 GitHub API 请求头".to_owned())?;
            }
        }

        unsafe {
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|_| {
                map_cancel_err(cancel, "已取消更新", "网络连接失败，请检查网络或代理设置")
            })?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())
                .map_err(|_| map_cancel_err(cancel, "已取消更新", "等待更新服务器响应超时"))?;
        }

        let status = query_status_code(request.0)?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let raw_loc =
                query_location(request.0).ok_or_else(|| "更新重定向缺少目标地址".to_owned())?;
            current_url = resolve_redirect_location(&parsed.host, &raw_loc)?;
            continue;
        }
        if status != 200 {
            return Err(map_http_error(status));
        }
        let content_len = query_content_length(request.0);
        return Ok(ValidatedResponse {
            request,
            _connect: connect,
            _session: session,
            content_len,
        });
    }

    Err("更新重定向次数过多".to_owned())
}

fn read_response_chunks(
    request: &WinHttpHandle,
    cancel: &AtomicBool,
    cancel_msg: &str,
    read_err_msg: &str,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut buf = vec![0u8; CHUNK_BYTES];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(cancel_msg.to_owned());
        }
        let mut avail: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|_| map_cancel_err(cancel, cancel_msg, read_err_msg))?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(buf.len());
        let mut read: u32 = 0;
        unsafe {
            WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                to_read as u32,
                &mut read,
            )
            .map_err(|_| map_cancel_err(cancel, cancel_msg, read_err_msg))?;
        }
        if read == 0 {
            break;
        }
        on_chunk(&buf[..read as usize])?;
    }
    Ok(())
}

pub fn http_get_text(url: &str, max_bytes: usize, cancel: &AtomicBool) -> Result<String, String> {
    let resp = open_validated_response(url, cancel)?;
    if resp.content_len.is_some_and(|len| len > max_bytes as u64) {
        return Err("更新响应体积超出安全限制".to_owned());
    }
    let mut data = Vec::new();
    read_response_chunks(
        &resp.request,
        cancel,
        "已取消更新",
        "读取更新响应失败",
        |chunk| {
            if data.len().saturating_add(chunk.len()) > max_bytes {
                return Err("更新响应体积超出安全限制".to_owned());
            }
            data.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    String::from_utf8(data).map_err(|_| "更新响应不是有效的 UTF-8 文本".to_owned())
}

pub fn http_download_file(
    url: &str,
    dest: &Path,
    expected_size: u64,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<u64, String> {
    if expected_size > MAX_INSTALLER_BYTES {
        return Err("安装包体积超出安全限制".to_owned());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建更新缓存目录：{e}"))?;
    }
    let part = dest.with_extension("part");
    let _ = fs::remove_file(&part);

    let resp = open_validated_response(url, cancel)?;
    if resp
        .content_len
        .is_some_and(|len| len > MAX_INSTALLER_BYTES)
    {
        return Err("安装包体积超出安全限制".to_owned());
    }
    let total = resp.content_len.unwrap_or(expected_size);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&part)
        .map_err(|e| format!("无法写入更新临时文件：{e}"))?;
    let mut downloaded: u64 = 0;
    on_progress(0, total);

    let result: Result<u64, String> = (|| {
        read_response_chunks(
            &resp.request,
            cancel,
            "已取消下载",
            "下载连接中断，请重试",
            |chunk| {
                let next_total = downloaded.saturating_add(chunk.len() as u64);
                if next_total > MAX_INSTALLER_BYTES {
                    return Err("安装包体积超出安全限制".to_owned());
                }
                file.write_all(chunk)
                    .map_err(|e| format!("写入安装包失败：{e}"))?;
                downloaded = next_total;
                on_progress(downloaded, total.max(downloaded));
                Ok(())
            },
        )?;
        if cancel.load(Ordering::Acquire) {
            return Err("已取消下载".to_owned());
        }
        if let Some(expected_len) = resp.content_len
            && downloaded != expected_len
        {
            return Err("安装包下载不完整，请重试".to_owned());
        }
        file.flush()
            .map_err(|e| format!("刷新安装包缓冲失败：{e}"))?;
        drop(file);
        crate::publish_file(&part, dest, true).map_err(|e| format!("提交安装包文件失败：{e}"))?;
        Ok(downloaded)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Holds a `FILE_SHARE_READ`-only handle to the verified installer so no same-user process can
/// write, delete, or rename the installer binary while FloatBean finishes its graceful exit.
pub struct LaunchedInstallerLock {
    _file: File,
}

fn normalize_final_path(raw: &str) -> PathBuf {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        let standard = format!(r"\\{unc}");
        if standard.len() < 260 {
            return PathBuf::from(standard);
        }
    } else if let Some(drive) = raw.strip_prefix(r"\\?\")
        && drive.len() < 260
    {
        return PathBuf::from(drive);
    }
    PathBuf::from(raw)
}

fn query_final_path(handle: HANDLE) -> Result<PathBuf, String> {
    let needed =
        unsafe { GetFinalPathNameByHandleW(handle, &mut [], FILE_NAME_NORMALIZED) } as usize;
    if needed == 0 || needed > MAX_FINAL_PATH_UTF16_LEN {
        return Err("无法解析安装包规范路径".to_owned());
    }
    let mut path_buf = vec![0u16; needed];
    let written =
        unsafe { GetFinalPathNameByHandleW(handle, &mut path_buf, FILE_NAME_NORMALIZED) } as usize;
    if written == 0 || written >= path_buf.len() {
        return Err("无法解析安装包规范路径".to_owned());
    }
    let text = String::from_utf16_lossy(&path_buf[..written]);
    Ok(normalize_final_path(&text))
}

/// Opens `path` with `FILE_SHARE_READ` only (blocking concurrent writers, renames, and deletes),
/// rejects directories and reparse points (symlinks/junctions), and computes its SHA-256 directly
/// from the locked handle.
struct LockedInstallerFile {
    file: File,
    final_path: PathBuf,
    sha256: String,
}

impl LockedInstallerFile {
    fn open_and_hash(path: &Path) -> Result<Self, String> {
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
            .map_err(|_| "未找到已下载的安装包，请重新下载".to_owned())?;
        let raw_handle = HANDLE(file.as_raw_handle());

        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(raw_handle, &mut info)
                .map_err(|_| "无法检查安装包文件属性".to_owned())?;
        }
        if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
            || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
        {
            return Err("拒绝执行符号链接或非普通安装包文件".to_owned());
        }

        let sha256 = match sha256_reader_cancelable(&mut file, || false) {
            Ok(Some(hash)) => hash,
            Ok(None) | Err(_) => {
                drop(file);
                let _ = fs::remove_file(path);
                return Err("读取安装包失败，已移除受损文件，请重新下载".to_owned());
            }
        };
        let final_path = query_final_path(raw_handle)?;

        Ok(Self {
            file,
            final_path,
            sha256,
        })
    }
}

fn normalized_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|comp| match comp {
            Component::Prefix(p) => Some(
                p.as_os_str()
                    .to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .to_ascii_lowercase(),
            ),
            Component::RootDir => None,
            Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            Component::CurDir | Component::ParentDir => None,
        })
        .collect()
}

fn path_is_within(path: &Path, parent: &Path) -> bool {
    let p = normalized_components(path);
    let base = normalized_components(parent);
    !base.is_empty() && p.len() >= base.len() && p[..base.len()] == base[..]
}

fn is_per_machine_install(exe: &Path) -> bool {
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(dir) = std::env::var_os(var) {
            let base = PathBuf::from(dir);
            if path_is_within(exe, &base) {
                return true;
            }
        }
    }
    false
}

fn has_inno_uninstaller(exe_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(exe_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        name.starts_with("unins") && name.ends_with(".exe")
    })
}

const INSTALLER_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const INSTALLER_READY_POLL: std::time::Duration = std::time::Duration::from_millis(50);

fn make_ready_flag_path(installer_path: &Path) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file_name = format!("ready-{}-{stamp}.flag", std::process::id());
    installer_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(file_name)
}

fn wait_for_installer_handshake(
    child: &mut std::process::Child,
    ready_file: &Path,
    abort_file: &Path,
    timeout: std::time::Duration,
) -> Result<(), String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if ready_file.is_file() {
            let _ = fs::remove_file(ready_file);
            let _ = fs::remove_file(abort_file);
            return Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let _ = fs::remove_file(ready_file);
                let _ = fs::remove_file(abort_file);
                return Err(match status.code() {
                    Some(2 | 5) => "已取消管理员授权或安装被系统拒绝，已保留当前会话".to_owned(),
                    Some(code) => {
                        format!("安装程序未能启动（退出码 {code}），已保留当前会话")
                    }
                    None => "安装程序异常终止，已保留当前会话".to_owned(),
                });
            }
            Ok(None) => {}
            Err(err) => {
                let _ = fs::remove_file(ready_file);
                let _ = fs::remove_file(abort_file);
                return Err(format!("检测安装程序状态失败：{err}"));
            }
        }
        if std::time::Instant::now() >= deadline {
            // Write the abort sentinel so a late UAC approval exits InitializeSetup without
            // force-closing the retained FloatBean session.
            let _ = fs::write(abort_file, b"abort");
            let _ = fs::remove_file(ready_file);
            return Err("等待安装程序启动授权超时，已保留当前会话".to_owned());
        }
        std::thread::sleep(INSTALLER_READY_POLL);
    }
}

/// Verifies `installer_path` against `expected_sha256` while holding a `FILE_SHARE_READ`-only
/// handle (preventing TOCTOU write/rename/delete tampering), then launches the Inno Setup
/// installer in fully silent mode with `/RELAUNCH`, `/WAITPID=<pid>`, `/READYFILE=<path>`, and
/// `/ABORTFILE=<path>`. Waits for the installer to confirm readiness (post-UAC) before returning
/// `LaunchedInstallerLock` so declining UAC or early launch failures keep FloatBean running.
pub fn verify_and_launch_installer(
    installer_path: &Path,
    expected_sha256: &str,
) -> Result<LaunchedInstallerLock, String> {
    let locked = LockedInstallerFile::open_and_hash(installer_path)?;
    if let Err(err) = verify_sha256_hex(expected_sha256, &locked.sha256) {
        drop(locked);
        let _ = fs::remove_file(installer_path);
        return Err(err.to_string());
    }

    let ready_file = make_ready_flag_path(installer_path);
    let abort_file = ready_file.with_extension("abort");
    let _ = fs::remove_file(&ready_file);
    let _ = fs::remove_file(&abort_file);

    let wait_pid = format!("/WAITPID={}", std::process::id());
    let ready_arg = format!("/READYFILE={}", ready_file.display());
    let abort_arg = format!("/ABORTFILE={}", abort_file.display());
    let mut args = vec![
        "/SP-".to_owned(),
        "/VERYSILENT".to_owned(),
        "/SUPPRESSMSGBOXES".to_owned(),
        "/CLOSEAPPLICATIONS".to_owned(),
        "/FORCECLOSEAPPLICATIONS".to_owned(),
        "/NORESTART".to_owned(),
        "/RELAUNCH".to_owned(),
        wait_pid,
        ready_arg,
        abort_arg,
    ];
    if let Ok(exe) = std::env::current_exe() {
        args.push(format!("/FALLBACKEXE={}", exe.display()));
        if is_per_machine_install(&exe) {
            args.push("/ALLUSERS".to_owned());
        } else if let Some(exe_dir) = exe.parent()
            && !has_inno_uninstaller(exe_dir)
        {
            args.push("/CURRENTUSER".to_owned());
            args.push(format!("/DIR={}", exe_dir.display()));
        }
    }

    // Spawn while `locked.file` (`FILE_SHARE_READ` only) is still open so no other process
    // can modify, delete, or rename the binary between SHA-256 verification and execution.
    let mut child = Command::new(&locked.final_path)
        .args(&args)
        .spawn()
        .map_err(|e| format!("启动安装程序失败：{e}"))?;
    wait_for_installer_handshake(
        &mut child,
        &ready_file,
        &abort_file,
        INSTALLER_READY_TIMEOUT,
    )?;
    Ok(LaunchedInstallerLock { _file: locked.file })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_installer_file_blocks_concurrent_writes_and_deletes_until_dropped() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "floatbean-toctou-{}-{stamp}.bin",
            std::process::id()
        ));
        let payload = b"verified-installer-bytes";
        fs::write(&path, payload).unwrap();

        let locked = LockedInstallerFile::open_and_hash(&path).unwrap();
        assert_eq!(locked.sha256, fb_core::sha256_hex(payload));
        assert!(
            OpenOptions::new().write(true).open(&path).is_err(),
            "FILE_SHARE_READ lock must reject concurrent writers"
        );
        assert!(
            fs::remove_file(&path).is_err(),
            "FILE_SHARE_READ lock must reject concurrent deletes"
        );

        drop(locked);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn locked_installer_file_allows_spawning_while_blocking_writes() {
        let comspec = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        let locked = LockedInstallerFile::open_and_hash(&comspec).unwrap();
        let status = Command::new(&locked.final_path)
            .args(["/C", "exit", "0"])
            .status()
            .expect("Windows CreateProcessW must succeed while FILE_SHARE_READ handle is held");
        assert!(status.success());
        drop(locked);
    }

    #[test]
    fn verify_and_launch_removes_tampered_file_on_checksum_mismatch() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "floatbean-tamper-{}-{stamp}.bin",
            std::process::id()
        ));
        fs::write(&path, b"tampered-bytes").unwrap();

        let err = match verify_and_launch_installer(&path, &"0".repeat(64)) {
            Ok(_) => panic!("tampered file must fail verification"),
            Err(err) => err,
        };
        assert!(err.contains("SHA-256"));
        assert!(!path.exists(), "tampered installer must be deleted");
    }

    #[test]
    fn normalize_final_path_preserves_unc_and_long_paths() {
        assert_eq!(
            normalize_final_path(r"\\?\C:\Users\Demo\setup.exe"),
            PathBuf::from(r"C:\Users\Demo\setup.exe")
        );
        assert_eq!(
            normalize_final_path(r"\\?\UNC\server\share\setup.exe"),
            PathBuf::from(r"\\server\share\setup.exe")
        );
        let long = format!(r"\\?\C:\{}\setup.exe", "a".repeat(270));
        assert_eq!(normalize_final_path(&long), PathBuf::from(&long));
    }

    #[test]
    fn path_is_within_uses_path_components_not_string_prefix() {
        assert!(path_is_within(
            Path::new(r"C:\Program Files\FloatBean\floatbean.exe"),
            Path::new(r"C:\Program Files")
        ));
        assert!(!path_is_within(
            Path::new(r"C:\Program Files2\FloatBean\floatbean.exe"),
            Path::new(r"C:\Program Files")
        ));
    }

    #[test]
    fn redirect_location_resolution_supports_relative_paths_and_rejects_untrusted_hosts() {
        assert_eq!(
            resolve_redirect_location(
                "github.com",
                "/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt"
            )
            .unwrap(),
            "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt"
        );
        assert!(
            resolve_redirect_location("github.com", "/other/repo/releases/download/v1/a.exe")
                .is_err()
        );
        assert!(resolve_redirect_location("github.com", "//evil.example.com/a").is_err());
        assert!(resolve_redirect_location("github.com", "https://evil.example.com/a").is_err());
        assert!(
            resolve_redirect_location(
                "github.com",
                "https://github.com:8080/xiaojun48264/FloatBean/releases/"
            )
            .is_err()
        );
    }

    #[test]
    fn installer_handshake_reports_uac_cancel_and_accepts_ready_signal() {
        let comspec = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        let flag = make_ready_flag_path(&std::env::temp_dir().join("dummy.exe"));
        let abort = flag.with_extension("abort");
        let _ = fs::remove_file(&flag);
        let _ = fs::remove_file(&abort);

        // Simulate UAC decline (Inno Setup exit code 5) before ready flag is created.
        let mut declined = Command::new(&comspec)
            .args(["/C", "exit", "5"])
            .spawn()
            .unwrap();
        let err = wait_for_installer_handshake(
            &mut declined,
            &flag,
            &abort,
            std::time::Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(err.contains("已保留当前会话"), "got: {err}");

        // Simulate timeout writing the abort sentinel so late UAC approval exits cleanly.
        let mut slow_child = Command::new(&comspec)
            .args(["/C", "ping", "-n", "4", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let timeout_err = wait_for_installer_handshake(
            &mut slow_child,
            &flag,
            &abort,
            std::time::Duration::from_millis(80),
        )
        .unwrap_err();
        assert!(timeout_err.contains("超时"), "got: {timeout_err}");
        assert!(abort.is_file(), "timeout must write abort sentinel");
        let _ = fs::remove_file(&abort);
        let _ = slow_child.kill();
        let _ = slow_child.wait();

        // Simulate installer reaching InitializeSetup and writing the ready flag.
        let mut ready_child = Command::new(&comspec)
            .args(["/C", "ping", "-n", "4", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let writer_flag = flag.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            fs::write(&writer_flag, b"ready").unwrap();
        });
        wait_for_installer_handshake(
            &mut ready_child,
            &flag,
            &abort,
            std::time::Duration::from_secs(3),
        )
        .unwrap();
        writer.join().unwrap();
        assert!(!flag.exists(), "ready flag should be cleaned up");
        let _ = ready_child.kill();
        let _ = ready_child.wait();
    }
}

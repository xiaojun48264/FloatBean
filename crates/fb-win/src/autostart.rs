//! Per-user Windows launch-at-login registration via
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` and
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run`.

use std::path::Path;
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, REG_SZ, REG_VALUE_TYPE,
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::PCWSTR;

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_APPROVED_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE_NAME: &str = "FloatBean";

/// Observed Windows per-user login startup state for FloatBean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchAtLoginStatus {
    /// Registered in `HKCU\...\Run` and not disabled by Windows Startup Apps / Task Manager.
    Enabled,
    /// Not registered in `HKCU\...\Run`.
    Disabled,
    /// Registered in `HKCU\...\Run`, but explicitly disabled in Windows Startup Apps / Task Manager.
    DisabledBySystem,
}

impl LaunchAtLoginStatus {
    pub const fn is_registered(self) -> bool {
        matches!(self, Self::Enabled | Self::DisabledBySystem)
    }
}

struct OwnedRegKey(HKEY);

impl Drop for OwnedRegKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_not_found(err: WIN32_ERROR) -> bool {
    err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND
}

fn format_run_command(exe: &Path) -> Result<String, String> {
    let exe_str = exe.to_string_lossy();
    if exe_str.is_empty()
        || exe_str
            .chars()
            .any(|c| matches!(c, '"' | '\0' | '\r' | '\n'))
    {
        return Err("当前程序路径无法写入系统启动项".into());
    }
    Ok(format!("\"{exe_str}\""))
}

fn parse_run_command_exe(command: &str) -> Option<String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = &rest[..end];
        (!exe.is_empty()).then(|| exe.to_owned())
    } else {
        let exe = trimmed.split_whitespace().next()?;
        (!exe.is_empty()).then(|| exe.to_owned())
    }
}

/// Windows stores per-user Task Manager / Startup Apps enablement in
/// `Explorer\StartupApproved\Run` as a 12-byte `REG_BINARY` payload where bit 0 of byte 0 is set
/// (`0x03`, `0x01`, etc.) when disabled and clear (`0x02`, `0x06`, etc.) when enabled.
fn startup_approved_disabled(bytes: &[u8]) -> bool {
    !bytes.is_empty() && (bytes[0] & 0x01) != 0
}

fn classify_registry_state(
    run_value: Option<&str>,
    approved_bytes: Option<&[u8]>,
) -> LaunchAtLoginStatus {
    if run_value.and_then(parse_run_command_exe).is_none() {
        return LaunchAtLoginStatus::Disabled;
    }
    if approved_bytes.is_some_and(startup_approved_disabled) {
        return LaunchAtLoginStatus::DisabledBySystem;
    }
    LaunchAtLoginStatus::Enabled
}

fn open_hkcu_key(subkey: &str, access: u32) -> Result<Option<OwnedRegKey>, WIN32_ERROR> {
    let wide = to_wide(subkey);
    let mut handle = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide.as_ptr()),
            Some(0),
            windows::Win32::System::Registry::REG_SAM_FLAGS(access),
            &mut handle,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(Some(OwnedRegKey(handle)))
    } else if is_not_found(status) {
        Ok(None)
    } else {
        Err(status)
    }
}

fn create_hkcu_key(subkey: &str, access: u32) -> Result<OwnedRegKey, WIN32_ERROR> {
    if let Some(existing) = open_hkcu_key(subkey, access)? {
        return Ok(existing);
    }
    let wide = to_wide(subkey);
    let mut handle = HKEY::default();
    let status = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()), &mut handle) };
    if status == ERROR_SUCCESS {
        Ok(OwnedRegKey(handle))
    } else {
        Err(status)
    }
}

fn query_reg_value(
    key: HKEY,
    name: &str,
) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, WIN32_ERROR> {
    let wide = to_wide(name);
    let mut value_type = REG_VALUE_TYPE::default();
    let mut len = 0u32;
    let first = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(wide.as_ptr()),
            None,
            Some(&mut value_type),
            None,
            Some(&mut len),
        )
    };
    if is_not_found(first) {
        return Ok(None);
    }
    if first != ERROR_SUCCESS && first != ERROR_MORE_DATA {
        return Err(first);
    }
    let mut buf = vec![0u8; len as usize];
    let second = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(wide.as_ptr()),
            None,
            Some(&mut value_type),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if is_not_found(second) {
        return Ok(None);
    }
    if second != ERROR_SUCCESS {
        return Err(second);
    }
    buf.truncate(len as usize);
    Ok(Some((value_type, buf)))
}

fn query_string_value(subkey: &str, name: &str) -> Option<String> {
    let key = open_hkcu_key(subkey, KEY_QUERY_VALUE.0).ok()??;
    let (ty, bytes) = query_reg_value(key.0, name).ok()??;
    if ty != REG_SZ || bytes.len() < 2 {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&chunk| u16::from_le_bytes(chunk))
        .take_while(|&unit| unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn query_binary_value(subkey: &str, name: &str) -> Option<Vec<u8>> {
    let key = open_hkcu_key(subkey, KEY_QUERY_VALUE.0).ok()??;
    let (ty, bytes) = query_reg_value(key.0, name).ok()??;
    (ty == REG_BINARY).then_some(bytes)
}

fn status_in_keys(
    run_subkey: &str,
    approved_subkey: &str,
    value_name: &str,
) -> LaunchAtLoginStatus {
    let run_value = query_string_value(run_subkey, value_name);
    let approved_value = query_binary_value(approved_subkey, value_name);
    classify_registry_state(run_value.as_deref(), approved_value.as_deref())
}

fn set_in_keys(
    run_subkey: &str,
    approved_subkey: &str,
    value_name: &str,
    exe: &Path,
    enabled: bool,
) -> Result<LaunchAtLoginStatus, String> {
    if enabled {
        let command = format_run_command(exe)?;
        let key = create_hkcu_key(run_subkey, KEY_SET_VALUE.0)
            .map_err(|e| format!("无法打开系统启动项注册表（错误码 {}）", e.0))?;
        let name_w = to_wide(value_name);
        let value_w = to_wide(&command);
        let bytes: Vec<u8> = value_w.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        let status = unsafe {
            RegSetValueExW(
                key.0,
                PCWSTR(name_w.as_ptr()),
                Some(0),
                REG_SZ,
                Some(&bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("写入系统启动项失败（错误码 {}）", status.0));
        }
        Ok(status_in_keys(run_subkey, approved_subkey, value_name))
    } else {
        let Some(key) = open_hkcu_key(run_subkey, KEY_SET_VALUE.0)
            .map_err(|e| format!("无法打开系统启动项注册表（错误码 {}）", e.0))?
        else {
            return Ok(LaunchAtLoginStatus::Disabled);
        };
        let name_w = to_wide(value_name);
        let status = unsafe { RegDeleteValueW(key.0, PCWSTR(name_w.as_ptr())) };
        if status != ERROR_SUCCESS && !is_not_found(status) {
            return Err(format!("移除系统启动项失败（错误码 {}）", status.0));
        }
        Ok(LaunchAtLoginStatus::Disabled)
    }
}

/// Query FloatBean's current per-user Windows login startup status.
pub fn launch_at_login_status() -> LaunchAtLoginStatus {
    status_in_keys(RUN_SUBKEY, STARTUP_APPROVED_SUBKEY, VALUE_NAME)
}

/// Register or remove FloatBean from the current user's Windows login startup (`HKCU\...\Run`).
pub fn set_launch_at_login(enabled: bool) -> Result<LaunchAtLoginStatus, String> {
    let exe = std::env::current_exe().map_err(|_| "无法获取当前程序路径".to_owned())?;
    set_in_keys(
        RUN_SUBKEY,
        STARTUP_APPROVED_SUBKEY,
        VALUE_NAME,
        &exe,
        enabled,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn command_formatting_parsing_and_approval_classification() {
        let path = Path::new(r"C:\Program Files\FloatBean\floatbean.exe");
        let cmd = format_run_command(path).unwrap();
        assert_eq!(cmd, r#""C:\Program Files\FloatBean\floatbean.exe""#);
        assert_eq!(
            parse_run_command_exe(&cmd).as_deref(),
            Some(r"C:\Program Files\FloatBean\floatbean.exe")
        );
        assert_eq!(
            parse_run_command_exe(r"C:\FloatBean\floatbean.exe --quiet").as_deref(),
            Some(r"C:\FloatBean\floatbean.exe")
        );
        assert!(format_run_command(Path::new("")).is_err());
        assert!(format_run_command(Path::new("C:\\bad\"path.exe")).is_err());

        assert_eq!(
            classify_registry_state(None, None),
            LaunchAtLoginStatus::Disabled
        );
        assert_eq!(
            classify_registry_state(Some(&cmd), None),
            LaunchAtLoginStatus::Enabled
        );
        assert_eq!(
            classify_registry_state(Some(&cmd), Some(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
            LaunchAtLoginStatus::Enabled
        );
        assert_eq!(
            classify_registry_state(Some(&cmd), Some(&[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
            LaunchAtLoginStatus::DisabledBySystem
        );
    }

    #[test]
    fn win32_registry_round_trip_uses_isolated_test_subkey() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = format!(
            r"Software\FloatBean\TestAutostart-{}-{stamp}",
            std::process::id()
        );
        let run = format!(r"{root}\Run");
        let approved = format!(r"{root}\StartupApproved");
        let exe = Path::new(r"C:\Users\Tester\AppData\Local\FloatBean\floatbean.exe");

        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let wide = to_wide(&self.0);
                unsafe {
                    let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()));
                }
            }
        }
        let _cleanup = Cleanup(root);

        assert_eq!(
            status_in_keys(&run, &approved, VALUE_NAME),
            LaunchAtLoginStatus::Disabled
        );

        let enabled = set_in_keys(&run, &approved, VALUE_NAME, exe, true).unwrap();
        assert_eq!(enabled, LaunchAtLoginStatus::Enabled);
        assert_eq!(
            status_in_keys(&run, &approved, VALUE_NAME),
            LaunchAtLoginStatus::Enabled
        );

        // Simulate Windows Task Manager disabling the entry in StartupApproved\Run.
        let approved_key = create_hkcu_key(&approved, KEY_SET_VALUE.0).unwrap();
        let name_w = to_wide(VALUE_NAME);
        let disabled_payload = [0x03u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let set_status = unsafe {
            RegSetValueExW(
                approved_key.0,
                PCWSTR(name_w.as_ptr()),
                Some(0),
                REG_BINARY,
                Some(&disabled_payload),
            )
        };
        assert_eq!(set_status, ERROR_SUCCESS);
        assert_eq!(
            status_in_keys(&run, &approved, VALUE_NAME),
            LaunchAtLoginStatus::DisabledBySystem
        );

        let disabled = set_in_keys(&run, &approved, VALUE_NAME, exe, false).unwrap();
        assert_eq!(disabled, LaunchAtLoginStatus::Disabled);
        assert_eq!(
            status_in_keys(&run, &approved, VALUE_NAME),
            LaunchAtLoginStatus::Disabled
        );
        // Removing an already-absent entry is idempotent.
        assert_eq!(
            set_in_keys(&run, &approved, VALUE_NAME, exe, false).unwrap(),
            LaunchAtLoginStatus::Disabled
        );
    }
}

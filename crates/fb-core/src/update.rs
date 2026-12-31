//! Pure, platform-independent software update contracts, GitHub Release JSON parsing,
//! SemVer 2.0.0 comparison, HTTPS host/repo allowlist validation, and SHA256SUMS verification.

use std::cmp::Ordering;
use std::fmt;
use std::path::PathBuf;

use crate::json::parse_json;

const UPDATE_REPO: &str = "xiaojun48264/FloatBean";
pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/xiaojun48264/FloatBean/releases/latest";
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const ALLOWED_UPDATE_HOSTS: [&str; 5] = [
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

fn has_leading_zero(digits: &str) -> bool {
    digits.len() > 1 && digits.starts_with('0')
}

fn is_valid_semver_ident_list(raw: &str, reject_numeric_leading_zero: bool) -> bool {
    !raw.is_empty()
        && raw.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && (!reject_numeric_leading_zero
                    || !segment.bytes().all(|b| b.is_ascii_digit())
                    || !has_leading_zero(segment))
        })
}

impl SemVer {
    pub fn parse(raw: &str) -> Result<Self, UpdateError> {
        let trimmed = raw.trim();
        let without_v = trimmed.strip_prefix('v').unwrap_or(trimmed);
        let without_build = match without_v.split_once('+') {
            Some((before, build)) => {
                if !is_valid_semver_ident_list(build, false) {
                    return Err(UpdateError::InvalidVersion(raw.to_owned()));
                }
                before
            }
            None => without_v,
        };
        let (core, prerelease) = match without_build.split_once('-') {
            Some((c, p)) if is_valid_semver_ident_list(p, true) => (c, Some(p.to_owned())),
            Some(_) => return Err(UpdateError::InvalidVersion(raw.to_owned())),
            None => (without_build, None),
        };
        let mut parts = core.split('.');
        let parse_part = |part: Option<&str>| -> Result<u64, UpdateError> {
            let s = part.ok_or_else(|| UpdateError::InvalidVersion(raw.to_owned()))?;
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) || has_leading_zero(s) {
                return Err(UpdateError::InvalidVersion(raw.to_owned()));
            }
            s.parse::<u64>()
                .map_err(|_| UpdateError::InvalidVersion(raw.to_owned()))
        };
        let major = parse_part(parts.next())?;
        let minor = parse_part(parts.next())?;
        let patch = parse_part(parts.next())?;
        if parts.next().is_some() {
            return Err(UpdateError::InvalidVersion(raw.to_owned()));
        }
        Ok(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.prerelease {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(nx), Ok(ny)) => nx.cmp(&ny),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Returns true iff `candidate` is strictly newer than `current` under SemVer 2.0.0.
pub fn is_newer_version(current: &str, candidate: &str) -> Result<bool, UpdateError> {
    let cur = SemVer::parse(current)?;
    let cand = SemVer::parse(candidate)?;
    Ok(cand > cur)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRelease {
    pub version: String,
    pub notes: String,
    pub setup_name: String,
    pub setup_url: String,
    pub setup_size: u64,
    pub checksums_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate {
        current_version: String,
    },
    Available {
        release: UpdateRelease,
    },
    Downloading {
        release: UpdateRelease,
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    Verifying {
        release: UpdateRelease,
    },
    ReadyToInstall {
        release: UpdateRelease,
        installer_path: PathBuf,
        sha256: String,
    },
    Installing {
        release: UpdateRelease,
    },
    Failed {
        message: String,
        release: Option<UpdateRelease>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateAction {
    Check { silent: bool },
    Download,
    Cancel,
    Install,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    InvalidJson(String),
    DraftRelease,
    PrereleaseNotAllowed,
    InvalidVersion(String),
    MissingSetupAsset,
    MissingChecksumsAsset,
    DuplicateAsset(String),
    UntrustedUrl(String),
    ChecksumNotFound(String),
    ConflictingChecksum(String),
    InvalidChecksumFormat(String),
    ChecksumMismatch,
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(reason) => write!(f, "更新清单解析失败：{reason}"),
            Self::DraftRelease => f.write_str("目标版本仍为草稿，暂不可更新"),
            Self::PrereleaseNotAllowed => f.write_str("目标版本为预发布版本，暂不自动更新"),
            Self::InvalidVersion(v) => write!(f, "版本号格式无效：{v}"),
            Self::MissingSetupAsset => f.write_str("发布页缺少 Windows x64 安装包"),
            Self::MissingChecksumsAsset => f.write_str("发布页缺少 SHA256SUMS.txt 校验文件"),
            Self::DuplicateAsset(name) => write!(f, "更新清单包含重复资源项：{name}"),
            Self::UntrustedUrl(url) => write!(f, "拒绝访问不受信任的更新地址：{url}"),
            Self::ChecksumNotFound(name) => write!(f, "SHA256SUMS.txt 中未找到 {name} 的校验值"),
            Self::ConflictingChecksum(name) => {
                write!(f, "SHA256SUMS.txt 中存在冲突的 {name} 校验值")
            }
            Self::InvalidChecksumFormat(v) => write!(f, "SHA-256 校验值格式无效：{v}"),
            Self::ChecksumMismatch => f.write_str("安装包 SHA-256 校验失败，已中止安装"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// Splits an HTTPS URL into lowercase `(host, path_and_query)` after verifying scheme, port 443,
/// absence of userinfo/control characters/backslashes, and host allowlist membership.
fn split_validated_url(url: &str) -> Result<(String, &str), UpdateError> {
    if url
        .bytes()
        .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\')
    {
        return Err(UpdateError::UntrustedUrl(url.to_owned()));
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| UpdateError::UntrustedUrl(url.to_owned()))?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let path_and_query = &rest[authority_end..];
    if authority.is_empty() || authority.contains('@') {
        return Err(UpdateError::UntrustedUrl(url.to_owned()));
    }
    let host = match authority.split_once(':') {
        Some((h, port)) => {
            if port != "443" {
                return Err(UpdateError::UntrustedUrl(url.to_owned()));
            }
            h
        }
        None => authority,
    }
    .to_ascii_lowercase();
    if !ALLOWED_UPDATE_HOSTS.contains(&host.as_str()) {
        return Err(UpdateError::UntrustedUrl(url.to_owned()));
    }
    Ok((host, path_and_query))
}

fn contains_path_traversal(path_lower: &str) -> bool {
    path_lower.contains("..")
        || path_lower.contains("%2e")
        || path_lower.contains("%2f")
        || path_lower.contains("%5c")
}

fn extract_validated_host_and_path(url: &str) -> Result<(String, String), UpdateError> {
    let (host, path_and_query) = split_validated_url(url)?;
    let path_lower = path_and_query
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if contains_path_traversal(&path_lower) {
        return Err(UpdateError::UntrustedUrl(url.to_owned()));
    }
    let repo_lower = UPDATE_REPO.to_ascii_lowercase();
    if host == "github.com" {
        let allowed_prefix = format!("/{repo_lower}/releases/");
        if !path_lower.starts_with(&allowed_prefix) {
            return Err(UpdateError::UntrustedUrl(url.to_owned()));
        }
    } else if host == "api.github.com" {
        let allowed_base = format!("/repos/{repo_lower}/releases");
        let allowed_prefix = format!("{allowed_base}/");
        if path_lower != allowed_base && !path_lower.starts_with(&allowed_prefix) {
            return Err(UpdateError::UntrustedUrl(url.to_owned()));
        }
    }
    Ok((host, path_lower))
}

/// Ensures update requests and redirects only ever hit HTTPS (port 443) endpoints on trusted GitHub
/// hosts, and keeps `github.com` / `api.github.com` requests scoped to `UPDATE_REPO`.
pub fn validate_update_url(url: &str) -> Result<(), UpdateError> {
    extract_validated_host_and_path(url).map(|_| ())
}

/// Ensures release download URLs parsed from GitHub Releases JSON point strictly to the exact
/// `UPDATE_REPO` release tag and asset filename.
fn validate_repo_release_download_url(
    url: &str,
    expected_tag: &str,
    expected_filename: &str,
) -> Result<(), UpdateError> {
    let (host, path_lower) = extract_validated_host_and_path(url)?;
    if host != "github.com" {
        return Err(UpdateError::UntrustedUrl(url.to_owned()));
    }
    let expected_path = format!(
        "/{}/releases/download/{}/{}",
        UPDATE_REPO.to_ascii_lowercase(),
        expected_tag.to_ascii_lowercase(),
        expected_filename.to_ascii_lowercase()
    );
    if path_lower != expected_path {
        return Err(UpdateError::UntrustedUrl(url.to_owned()));
    }
    Ok(())
}

fn is_safe_single_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains(':')
        && !name.bytes().any(|b| b.is_ascii_control())
}

/// Parses a GitHub `releases/latest` JSON payload and locates the exact Windows x64 setup installer
/// (`floatbean-<version>-windows-x64-setup.exe`) and `SHA256SUMS.txt` assets matching
/// `.github/workflows/release.yml`.
pub fn parse_github_release_json(json_text: &str) -> Result<UpdateRelease, UpdateError> {
    let root = parse_json(json_text).map_err(UpdateError::InvalidJson)?;
    let obj = root
        .as_object()
        .ok_or_else(|| UpdateError::InvalidJson("root is not an object".into()))?;

    match obj.get_bool("draft") {
        Some(false) => {}
        Some(true) => return Err(UpdateError::DraftRelease),
        None => return Err(UpdateError::InvalidJson("missing draft flag".into())),
    }
    match obj.get_bool("prerelease") {
        Some(false) => {}
        Some(true) => return Err(UpdateError::PrereleaseNotAllowed),
        None => return Err(UpdateError::InvalidJson("missing prerelease flag".into())),
    }

    let tag = obj
        .get_str("tag_name")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| UpdateError::InvalidJson("missing tag_name".into()))?
        .trim()
        .to_owned();
    let semver = SemVer::parse(&tag)?;
    if semver.prerelease.is_some() {
        return Err(UpdateError::PrereleaseNotAllowed);
    }
    let version = semver.to_string();

    let notes = obj
        .get_str("body")
        .map(str::trim)
        .unwrap_or("")
        .replace("\r\n", "\n");

    let assets = obj
        .get_array("assets")
        .ok_or_else(|| UpdateError::InvalidJson("missing assets array".into()))?;

    let expected_setup = format!("floatbean-{version}-windows-x64-setup.exe");
    let mut setup_asset: Option<(String, String, u64)> = None;
    let mut checksums_url: Option<String> = None;

    for item in assets {
        let Some(asset) = item.as_object() else {
            continue;
        };
        let Some(name) = asset.get_str("name") else {
            continue;
        };
        if !is_safe_single_filename(name) {
            continue;
        }
        let Some(url) = asset.get_str("browser_download_url") else {
            continue;
        };
        let size = asset.get_u64("size").unwrap_or(0);
        if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
            if checksums_url.is_some() {
                return Err(UpdateError::DuplicateAsset("SHA256SUMS.txt".into()));
            }
            checksums_url = Some(url.to_owned());
        } else if name.eq_ignore_ascii_case(&expected_setup) {
            if setup_asset.is_some() {
                return Err(UpdateError::DuplicateAsset(expected_setup));
            }
            setup_asset = Some((expected_setup.clone(), url.to_owned(), size));
        }
    }

    let (setup_name, setup_url, setup_size) = setup_asset.ok_or(UpdateError::MissingSetupAsset)?;
    let checksums_url = checksums_url.ok_or(UpdateError::MissingChecksumsAsset)?;
    validate_repo_release_download_url(&setup_url, &tag, &setup_name)?;
    validate_repo_release_download_url(&checksums_url, &tag, "SHA256SUMS.txt")?;

    Ok(UpdateRelease {
        version,
        notes,
        setup_name,
        setup_url,
        setup_size,
        checksums_url,
    })
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Extracts the expected lowercase 64-hex SHA-256 checksum for `filename` from `SHA256SUMS.txt`.
/// Rejects conflicting duplicate entries for the same filename.
pub fn parse_sha256sums(text: &str, filename: &str) -> Result<String, UpdateError> {
    let mut found: Option<String> = None;
    for raw_line in text.trim_start_matches('\u{FEFF}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hash_part, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let trimmed_rest = rest.trim();
        let without_star = trimmed_rest.strip_prefix('*').unwrap_or(trimmed_rest);
        let candidate_name = without_star.strip_prefix("./").unwrap_or(without_star);
        if candidate_name.eq_ignore_ascii_case(filename) {
            if !is_sha256_hex(hash_part) {
                return Err(UpdateError::InvalidChecksumFormat(hash_part.to_owned()));
            }
            let normalized = hash_part.to_ascii_lowercase();
            if let Some(prev) = &found {
                if prev != &normalized {
                    return Err(UpdateError::ConflictingChecksum(filename.to_owned()));
                }
            } else {
                found = Some(normalized);
            }
        }
    }
    found.ok_or_else(|| UpdateError::ChecksumNotFound(filename.to_owned()))
}

pub fn verify_sha256_hex(expected: &str, actual: &str) -> Result<(), UpdateError> {
    if !is_sha256_hex(expected) {
        return Err(UpdateError::InvalidChecksumFormat(expected.to_owned()));
    }
    if expected.eq_ignore_ascii_case(actual) {
        Ok(())
    } else {
        Err(UpdateError::ChecksumMismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256_hex;

    #[test]
    fn semver_compares_release_and_prerelease_and_rejects_invalid_formats() {
        assert!(is_newer_version("0.1.0", "v0.2.0").unwrap());
        assert!(is_newer_version("0.1.0-rc.1", "0.1.0").unwrap());
        assert!(is_newer_version("0.1.0-rc.2", "0.1.0-rc.10").unwrap());
        assert!(!is_newer_version("0.2.0", "v0.2.0").unwrap());
        assert!(!is_newer_version("0.2.0", "0.2.0-rc.1").unwrap());
        assert!(SemVer::parse("not-a-version").is_err());
        assert!(SemVer::parse("v0.2.0-../../evil").is_err());
        assert!(SemVer::parse("v0.2.0-rc..1").is_err());
        assert!(SemVer::parse("v0.2.0+").is_err());
        assert!(SemVer::parse("01.2.3").is_err());
        assert!(SemVer::parse("0.1.0-01").is_err());
        assert!(SemVer::parse("v0.2.0-rc.1+build.42").is_ok());
    }

    #[test]
    fn parses_github_release_payload_and_validates_urls() {
        let json = r###"{
            "tag_name": "v0.2.0",
            "name": "FloatBean v0.2.0",
            "draft": false,
            "prerelease": false,
            "body": "## 更新内容\r\n- 优化灵动岛弹簧动效\r\n- 支持应用内自动更新 \uD83D\uDE80",
            "assets": [
                {
                    "name": "floatbean-0.2.0-windows-x64.zip",
                    "size": 123456,
                    "browser_download_url": "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/floatbean-0.2.0-windows-x64.zip"
                },
                {
                    "name": "floatbean-0.2.0-windows-x64-setup.exe",
                    "size": 24680123,
                    "browser_download_url": "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/floatbean-0.2.0-windows-x64-setup.exe"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "size": 256,
                    "browser_download_url": "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt"
                }
            ]
        }"###;
        let release = parse_github_release_json(json).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.setup_name, "floatbean-0.2.0-windows-x64-setup.exe");
        assert_eq!(release.setup_size, 24680123);
        assert!(release.notes.contains("优化灵动岛弹簧动效"));
        assert!(release.notes.contains('\u{1F680}'));
    }

    #[test]
    fn rejects_prerelease_missing_flags_duplicate_assets_and_foreign_repo() {
        let missing_flags = r#"{"tag_name":"v0.2.0","assets":[]}"#;
        assert!(matches!(
            parse_github_release_json(missing_flags),
            Err(UpdateError::InvalidJson(_))
        ));
        let prerelease_json =
            r#"{"tag_name":"v0.2.0","draft":false,"prerelease":true,"assets":[]}"#;
        assert_eq!(
            parse_github_release_json(prerelease_json),
            Err(UpdateError::PrereleaseNotAllowed)
        );
        let rc_tag_json =
            r#"{"tag_name":"v0.2.0-rc.1","draft":false,"prerelease":false,"assets":[]}"#;
        assert_eq!(
            parse_github_release_json(rc_tag_json),
            Err(UpdateError::PrereleaseNotAllowed)
        );
        let duplicate_assets = r#"{
            "tag_name": "v0.2.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": "floatbean-0.2.0-windows-x64-setup.exe", "size": 100, "browser_download_url": "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/floatbean-0.2.0-windows-x64-setup.exe"},
                {"name": "floatbean-0.2.0-windows-x64-setup.exe", "size": 200, "browser_download_url": "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/floatbean-0.2.0-windows-x64-setup.exe"},
                {"name": "SHA256SUMS.txt", "size": 64, "browser_download_url": "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt"}
            ]
        }"#;
        assert!(matches!(
            parse_github_release_json(duplicate_assets),
            Err(UpdateError::DuplicateAsset(_))
        ));
        let foreign_repo_json = r#"{
            "tag_name": "v0.2.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": "floatbean-0.2.0-windows-x64-setup.exe", "size": 100, "browser_download_url": "https://github.com/attacker/EvilRepo/releases/download/v0.2.0/floatbean-0.2.0-windows-x64-setup.exe"},
                {"name": "SHA256SUMS.txt", "size": 64, "browser_download_url": "https://github.com/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt"}
            ]
        }"#;
        assert!(matches!(
            parse_github_release_json(foreign_repo_json),
            Err(UpdateError::UntrustedUrl(_))
        ));
    }

    #[test]
    fn rejects_untrusted_http_ports_traversal_or_foreign_repo_paths() {
        assert!(validate_update_url("http://github.com/xiaojun48264/FloatBean/releases/").is_err());
        assert!(validate_update_url("https://evil.example.com/setup.exe").is_err());
        assert!(validate_update_url("https://github.com@evil.example.com/setup.exe").is_err());
        assert!(
            validate_update_url("https://github.com:8080/xiaojun48264/FloatBean/releases/")
                .is_err()
        );
        assert!(
            validate_update_url("https://github.com/other/repo/releases/download/v1/a.exe")
                .is_err()
        );
        assert!(
            validate_update_url("https://github.com/xiaojun48264/FloatBean/releases/%2e%2e/a")
                .is_err()
        );
        assert!(
            validate_update_url(
                "https://api.github.com/repos/xiaojun48264/FloatBean/releases-other"
            )
            .is_err()
        );
        assert!(
            validate_update_url(
                "https://api.github.com/repos/xiaojun48264/FloatBean/releases/latest"
            )
            .is_ok()
        );
        assert!(validate_update_url("https://github.com:443/xiaojun48264/FloatBean/releases/download/v0.2.0/SHA256SUMS.txt").is_ok());
        assert!(
            validate_update_url("https://objects.githubusercontent.com/github-production/a")
                .is_ok()
        );
    }

    #[test]
    fn parses_verifies_and_rejects_conflicting_sha256sums() {
        let payload = b"fake-installer-payload";
        let hash = sha256_hex(payload);
        let sums = format!(
            "{hash}  floatbean-0.2.0-windows-x64-setup.exe\n\
             0000000000000000000000000000000000000000000000000000000000000000  other.zip\n"
        );
        let parsed = parse_sha256sums(&sums, "floatbean-0.2.0-windows-x64-setup.exe").unwrap();
        assert_eq!(parsed, hash);
        assert!(verify_sha256_hex(&parsed, &hash).is_ok());
        assert!(verify_sha256_hex(&parsed, &"a".repeat(64)).is_err());
        assert!(parse_sha256sums(&sums, "missing.exe").is_err());

        let conflicting = format!(
            "{hash}  floatbean-0.2.0-windows-x64-setup.exe\n\
             {}  floatbean-0.2.0-windows-x64-setup.exe\n",
            "b".repeat(64)
        );
        assert!(matches!(
            parse_sha256sums(&conflicting, "floatbean-0.2.0-windows-x64-setup.exe"),
            Err(UpdateError::ConflictingChecksum(_))
        ));
    }
}

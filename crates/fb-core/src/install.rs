//! Offline package lifecycle and resource integrity contracts.
//!
//! The installer owns a staged package separately from the active package. A failed upgrade can
//! therefore be discarded without touching the running version or the user's settings.

use std::fmt;

use crate::API_VERSION;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceDescriptor {
    pub name: String,
    pub version: String,
    pub size: u64,
    pub sha256: String,
}

impl ResourceDescriptor {
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        size: u64,
        sha256: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            size,
            sha256: sha256.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageManifest {
    pub app_version: String,
    pub protocol_version: u16,
    pub resources: Vec<ResourceDescriptor>,
    pub signature: String,
}

impl PackageManifest {
    pub fn new(
        app_version: impl Into<String>,
        protocol_version: u16,
        resources: Vec<ResourceDescriptor>,
        signature: impl Into<String>,
    ) -> Self {
        Self {
            app_version: app_version.into(),
            protocol_version,
            resources,
            signature: signature.into(),
        }
    }

    /// Verifies the manifest, its declared resources and the expected trusted signature.
    ///
    /// The signature is an input to the platform installer trust boundary. This pure crate
    /// compares the declaration with the configured trust value and does not perform certificate
    /// or Authenticode verification.
    pub fn verify(
        &self,
        resources: &[ResourceMaterial],
        trusted_signature: &str,
    ) -> Result<(), InstallError> {
        validate_manifest(self, resources, trusted_signature)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceMaterial {
    pub name: String,
    pub version: String,
    pub bytes: Vec<u8>,
    pub size: u64,
    pub sha256: String,
}

impl ResourceMaterial {
    pub fn from_bytes(name: impl Into<String>, version: impl Into<String>, bytes: Vec<u8>) -> Self {
        let size = bytes.len() as u64;
        let sha256 = sha256_hex(&bytes);
        Self {
            name: name.into(),
            version: version.into(),
            bytes,
            size,
            sha256,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallError {
    EmptyVersion,
    IncompatibleProtocol,
    MissingSignature,
    SignatureMismatch,
    EmptyResources,
    DuplicateResource,
    ResourceMissing,
    ResourceSizeMismatch,
    ResourceHashMismatch,
    NoActivePackage,
    UpgradeAlreadyStaged,
    NoUpgradeStaged,
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyVersion => "empty_version",
            Self::IncompatibleProtocol => "incompatible_protocol",
            Self::MissingSignature => "missing_signature",
            Self::SignatureMismatch => "signature_mismatch",
            Self::EmptyResources => "empty_resources",
            Self::DuplicateResource => "duplicate_resource",
            Self::ResourceMissing => "resource_missing",
            Self::ResourceSizeMismatch => "resource_size_mismatch",
            Self::ResourceHashMismatch => "resource_hash_mismatch",
            Self::NoActivePackage => "no_active_package",
            Self::UpgradeAlreadyStaged => "upgrade_already_staged",
            Self::NoUpgradeStaged => "no_upgrade_staged",
        })
    }
}

impl std::error::Error for InstallError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InstallState {
    Absent,
    Installed {
        manifest: PackageManifest,
        resources: Vec<ResourceMaterial>,
        settings: Vec<u8>,
    },
    Staged {
        active: PackageManifest,
        active_resources: Vec<ResourceMaterial>,
        candidate: PackageManifest,
        candidate_resources: Vec<ResourceMaterial>,
        settings: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallLifecycle {
    state: InstallState,
    trusted_signature: String,
}

impl Default for InstallLifecycle {
    fn default() -> Self {
        Self {
            state: InstallState::Absent,
            trusted_signature: String::new(),
        }
    }
}

impl InstallLifecycle {
    pub fn with_trusted_signature(signature: impl Into<String>) -> Self {
        Self {
            state: InstallState::Absent,
            trusted_signature: signature.into(),
        }
    }
    pub fn clean_install(
        &mut self,
        manifest: PackageManifest,
        resources: &[ResourceMaterial],
        settings: Vec<u8>,
    ) -> Result<(), InstallError> {
        validate_manifest(&manifest, resources, &self.trusted_signature)?;
        if !matches!(self.state, InstallState::Absent) {
            return Err(InstallError::NoActivePackage);
        }
        self.state = InstallState::Installed {
            manifest,
            resources: resources.to_vec(),
            settings,
        };
        Ok(())
    }

    pub fn begin_upgrade(
        &mut self,
        candidate: PackageManifest,
        resources: &[ResourceMaterial],
    ) -> Result<(), InstallError> {
        let (active, active_resources, settings) = match &self.state {
            InstallState::Installed {
                manifest,
                resources,
                settings,
            } => (manifest.clone(), resources.clone(), settings.clone()),
            InstallState::Staged { .. } => return Err(InstallError::UpgradeAlreadyStaged),
            InstallState::Absent => return Err(InstallError::NoActivePackage),
        };
        validate_manifest(&candidate, resources, &self.trusted_signature)?;
        if candidate.protocol_version != active.protocol_version {
            return Err(InstallError::IncompatibleProtocol);
        }
        self.state = InstallState::Staged {
            active,
            active_resources,
            candidate,
            candidate_resources: resources.to_vec(),
            settings,
        };
        Ok(())
    }

    pub fn commit_upgrade(&mut self) -> Result<(), InstallError> {
        let InstallState::Staged {
            candidate,
            candidate_resources,
            settings,
            ..
        } = std::mem::replace(&mut self.state, InstallState::Absent)
        else {
            return Err(InstallError::NoUpgradeStaged);
        };
        self.state = InstallState::Installed {
            manifest: candidate,
            resources: candidate_resources,
            settings,
        };
        Ok(())
    }

    pub fn rollback_upgrade(&mut self) -> Result<(), InstallError> {
        let InstallState::Staged {
            active,
            active_resources,
            settings,
            ..
        } = std::mem::replace(&mut self.state, InstallState::Absent)
        else {
            return Err(InstallError::NoUpgradeStaged);
        };
        self.state = InstallState::Installed {
            manifest: active,
            resources: active_resources,
            settings,
        };
        Ok(())
    }

    pub fn uninstall(&mut self, clear_settings: bool) -> Option<Vec<u8>> {
        match std::mem::replace(&mut self.state, InstallState::Absent) {
            InstallState::Installed { settings, .. } | InstallState::Staged { settings, .. }
                if !clear_settings =>
            {
                Some(settings)
            }
            _ => None,
        }
    }

    pub fn active_manifest(&self) -> Option<&PackageManifest> {
        match &self.state {
            InstallState::Installed { manifest, .. } => Some(manifest),
            InstallState::Staged { active, .. } => Some(active),
            InstallState::Absent => None,
        }
    }

    pub fn staged_manifest(&self) -> Option<&PackageManifest> {
        match &self.state {
            InstallState::Staged { candidate, .. } => Some(candidate),
            _ => None,
        }
    }

    pub fn active_resources(&self) -> Option<&[ResourceMaterial]> {
        match &self.state {
            InstallState::Installed { resources, .. } => Some(resources),
            InstallState::Staged {
                active_resources, ..
            } => Some(active_resources),
            InstallState::Absent => None,
        }
    }
}

fn validate_manifest(
    manifest: &PackageManifest,
    resources: &[ResourceMaterial],
    trusted_signature: &str,
) -> Result<(), InstallError> {
    if manifest.app_version.trim().is_empty() {
        return Err(InstallError::EmptyVersion);
    }
    if manifest.protocol_version != API_VERSION {
        return Err(InstallError::IncompatibleProtocol);
    }
    if manifest.signature.trim().is_empty() {
        return Err(InstallError::MissingSignature);
    }
    if trusted_signature.is_empty() || manifest.signature != trusted_signature {
        return Err(InstallError::SignatureMismatch);
    }
    if manifest.resources.is_empty() {
        return Err(InstallError::EmptyResources);
    }
    for (index, expected) in manifest.resources.iter().enumerate() {
        if manifest.resources[..index]
            .iter()
            .any(|previous| previous.name == expected.name)
        {
            return Err(InstallError::DuplicateResource);
        }
        let actual = resources
            .iter()
            .find(|material| material.name == expected.name)
            .ok_or(InstallError::ResourceMissing)?;
        if actual.size != expected.size {
            return Err(InstallError::ResourceSizeMismatch);
        }
        if actual.version != expected.version {
            return Err(InstallError::ResourceHashMismatch);
        }
        if !actual.sha256.eq_ignore_ascii_case(&expected.sha256) {
            return Err(InstallError::ResourceHashMismatch);
        }
        if actual.bytes.len() as u64 != actual.size || sha256_hex(&actual.bytes) != actual.sha256 {
            return Err(InstallError::ResourceHashMismatch);
        }
    }
    Ok(())
}

/// Streaming SHA-256 hasher (FIPS 180-4) using constant memory for large installer packages.
pub struct Sha256Hasher {
    state: [u32; 8],
    buffer: [u8; 64],
    buffer_len: usize,
    total_len: u64,
}

impl Default for Sha256Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256Hasher {
    const INITIAL: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    pub const fn new() -> Self {
        Self {
            state: Self::INITIAL,
            buffer: [0u8; 64],
            buffer_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut input: &[u8]) {
        self.total_len = self.total_len.wrapping_add(input.len() as u64);
        if self.buffer_len > 0 {
            let take = (64 - self.buffer_len).min(input.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&input[..take]);
            self.buffer_len += take;
            input = &input[take..];
            if self.buffer_len == 64 {
                let block = self.buffer;
                Self::compress(&mut self.state, &block);
                self.buffer_len = 0;
            }
        }
        while input.len() >= 64 {
            let (block, rest) = input.split_at(64);
            let chunk: &[u8; 64] = block.try_into().expect("64-byte sha256 block");
            Self::compress(&mut self.state, chunk);
            input = rest;
        }
        if !input.is_empty() {
            self.buffer[..input.len()].copy_from_slice(input);
            self.buffer_len = input.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buffer[self.buffer_len] = 0x80;
        self.buffer_len += 1;
        if self.buffer_len > 56 {
            self.buffer[self.buffer_len..64].fill(0);
            let block = self.buffer;
            Self::compress(&mut self.state, &block);
            self.buffer_len = 0;
        }
        self.buffer[self.buffer_len..56].fill(0);
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        Self::compress(&mut self.state, &block);
        let mut output = [0u8; 32];
        for (index, word) in self.state.into_iter().enumerate() {
            output[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        output
    }

    pub fn finalize_hex(self) -> String {
        let digest = self.finalize();
        let mut output = String::with_capacity(64);
        for byte in digest {
            output.push_str(&format!("{byte:02x}"));
        }
        output
    }

    fn compress(hash: &mut [u32; 8], chunk: &[u8; 64]) {
        const ROUND: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut words = [0u32; 64];
        for (index, word) in words[..16].iter_mut().enumerate() {
            let start = index * 4;
            *word = u32::from_be_bytes(chunk[start..start + 4].try_into().expect("word"));
        }
        for index in 16..64 {
            let x = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let y = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(x)
                .wrapping_add(words[index - 7])
                .wrapping_add(y);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7],
        );
        for index in 0..64 {
            let sigma_e = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ ((!e) & g);
            let temp_1 = h
                .wrapping_add(sigma_e)
                .wrapping_add(choice)
                .wrapping_add(ROUND[index])
                .wrapping_add(words[index]);
            let sigma_a = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp_2 = sigma_a.wrapping_add(majority);
            (h, g, f, e, d, c, b, a) = (
                g,
                f,
                e,
                d.wrapping_add(temp_1),
                c,
                b,
                a,
                temp_1.wrapping_add(temp_2),
            );
        }
        for (value, addend) in hash.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *value = value.wrapping_add(addend);
        }
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256Hasher::new();
    hasher.update(bytes);
    hasher.finalize_hex()
}

/// Streams a `Read` source in 64 KiB chunks into `Sha256Hasher`. Returns `Ok(None)` if
/// `should_cancel()` becomes true before EOF.
pub fn sha256_reader_cancelable<R: std::io::Read>(
    reader: &mut R,
    should_cancel: impl Fn() -> bool,
) -> std::io::Result<Option<String>> {
    let mut hasher = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if should_cancel() {
            return Ok(None);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    if should_cancel() {
        return Ok(None);
    }
    Ok(Some(hasher.finalize_hex()))
}

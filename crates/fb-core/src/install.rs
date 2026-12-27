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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceMaterial {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

impl ResourceMaterial {
    pub fn new(name: impl Into<String>, size: u64, sha256: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            size,
            sha256: sha256.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallError {
    EmptyVersion,
    IncompatibleProtocol,
    MissingSignature,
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
        settings: Vec<u8>,
    },
    Staged {
        active: PackageManifest,
        candidate: PackageManifest,
        settings: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallLifecycle {
    state: InstallState,
}

impl Default for InstallLifecycle {
    fn default() -> Self {
        Self {
            state: InstallState::Absent,
        }
    }
}

impl InstallLifecycle {
    pub fn clean_install(
        &mut self,
        manifest: PackageManifest,
        resources: &[ResourceMaterial],
        settings: Vec<u8>,
    ) -> Result<(), InstallError> {
        validate_manifest(&manifest, resources)?;
        self.state = InstallState::Installed { manifest, settings };
        Ok(())
    }

    pub fn begin_upgrade(
        &mut self,
        candidate: PackageManifest,
        resources: &[ResourceMaterial],
    ) -> Result<(), InstallError> {
        let (active, settings) = match &self.state {
            InstallState::Installed { manifest, settings } => (manifest.clone(), settings.clone()),
            InstallState::Staged { .. } => return Err(InstallError::UpgradeAlreadyStaged),
            InstallState::Absent => return Err(InstallError::NoActivePackage),
        };
        validate_manifest(&candidate, resources)?;
        if candidate.protocol_version != active.protocol_version {
            return Err(InstallError::IncompatibleProtocol);
        }
        self.state = InstallState::Staged {
            active,
            candidate,
            settings,
        };
        Ok(())
    }

    pub fn commit_upgrade(&mut self) -> Result<(), InstallError> {
        let InstallState::Staged {
            candidate,
            settings,
            ..
        } = std::mem::replace(&mut self.state, InstallState::Absent)
        else {
            return Err(InstallError::NoUpgradeStaged);
        };
        self.state = InstallState::Installed {
            manifest: candidate,
            settings,
        };
        Ok(())
    }

    pub fn rollback_upgrade(&mut self) -> Result<(), InstallError> {
        let InstallState::Staged {
            active, settings, ..
        } = std::mem::replace(&mut self.state, InstallState::Absent)
        else {
            return Err(InstallError::NoUpgradeStaged);
        };
        self.state = InstallState::Installed {
            manifest: active,
            settings,
        };
        Ok(())
    }

    pub fn uninstall(&mut self, clear_settings: bool) -> Option<Vec<u8>> {
        let settings = match std::mem::replace(&mut self.state, InstallState::Absent) {
            InstallState::Installed { settings, .. } | InstallState::Staged { settings, .. }
                if !clear_settings =>
            {
                Some(settings)
            }
            _ => None,
        };
        settings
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
}

fn validate_manifest(
    manifest: &PackageManifest,
    resources: &[ResourceMaterial],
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
        if !actual.sha256.eq_ignore_ascii_case(&expected.sha256) {
            return Err(InstallError::ResourceHashMismatch);
        }
    }
    Ok(())
}

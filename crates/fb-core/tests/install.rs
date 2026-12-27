use fb_core::{
    API_VERSION, InstallError, InstallLifecycle, PackageManifest, ResourceDescriptor,
    ResourceMaterial,
};

fn package(version: &str) -> (PackageManifest, Vec<ResourceMaterial>) {
    let resource = ResourceDescriptor::new("language-en-zh", "r1", 12, "aabb");
    let manifest = PackageManifest::new(version, API_VERSION, vec![resource], "signed");
    let material = ResourceMaterial::new("language-en-zh", 12, "AABB");
    (manifest, vec![material])
}

#[test]
fn clean_install_validates_resources_and_keeps_settings() {
    let (manifest, resources) = package("1.0.0");
    let mut lifecycle = InstallLifecycle::default();
    lifecycle
        .clean_install(manifest.clone(), &resources, b"settings".to_vec())
        .unwrap();
    assert_eq!(lifecycle.active_manifest(), Some(&manifest));
    assert_eq!(lifecycle.staged_manifest(), None);
}

#[test]
fn tampered_resource_blocks_install() {
    let (manifest, mut resources) = package("1.0.0");
    resources[0].size = 11;
    let mut lifecycle = InstallLifecycle::default();
    assert_eq!(
        lifecycle.clean_install(manifest, &resources, Vec::new()),
        Err(InstallError::ResourceSizeMismatch)
    );
    assert_eq!(lifecycle.active_manifest(), None);
}

#[test]
fn interrupted_upgrade_rolls_back_without_losing_active_settings() {
    let (active, resources) = package("1.0.0");
    let (candidate, candidate_resources) = package("1.1.0");
    let mut lifecycle = InstallLifecycle::default();
    lifecycle
        .clean_install(active.clone(), &resources, b"settings".to_vec())
        .unwrap();
    lifecycle
        .begin_upgrade(candidate, &candidate_resources)
        .unwrap();
    assert_eq!(lifecycle.active_manifest(), Some(&active));
    lifecycle.rollback_upgrade().unwrap();
    assert_eq!(lifecycle.active_manifest(), Some(&active));
    assert_eq!(lifecycle.staged_manifest(), None);
}

#[test]
fn committed_upgrade_changes_version_and_uninstall_can_preserve_settings() {
    let (active, resources) = package("1.0.0");
    let (candidate, candidate_resources) = package("1.1.0");
    let mut lifecycle = InstallLifecycle::default();
    lifecycle
        .clean_install(active, &resources, b"settings".to_vec())
        .unwrap();
    lifecycle
        .begin_upgrade(candidate.clone(), &candidate_resources)
        .unwrap();
    lifecycle.commit_upgrade().unwrap();
    assert_eq!(lifecycle.active_manifest(), Some(&candidate));
    assert_eq!(lifecycle.uninstall(false), Some(b"settings".to_vec()));
    assert_eq!(lifecycle.active_manifest(), None);
}

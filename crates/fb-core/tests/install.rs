use fb_core::{
    API_VERSION, InstallError, InstallLifecycle, PackageManifest, ResourceDescriptor,
    ResourceMaterial,
};

fn package(version: &str) -> (PackageManifest, Vec<ResourceMaterial>) {
    let material = ResourceMaterial::from_bytes("language-en-zh", "r1", b"language-data".to_vec());
    let resource = ResourceDescriptor::new(
        material.name.clone(),
        material.version.clone(),
        material.size,
        material.sha256.clone(),
    );
    let manifest = PackageManifest::new(version, API_VERSION, vec![resource], "signed");
    (manifest, vec![material])
}

#[test]
fn clean_install_validates_resources_and_keeps_settings() {
    let (manifest, resources) = package("1.0.0");
    let mut lifecycle = InstallLifecycle::with_trusted_signature("signed");
    lifecycle
        .clean_install(manifest.clone(), &resources, b"settings".to_vec())
        .unwrap();
    assert_eq!(lifecycle.active_manifest(), Some(&manifest));
    assert_eq!(lifecycle.staged_manifest(), None);
}

#[test]
fn tampered_resource_blocks_install() {
    let (manifest, mut resources) = package("1.0.0");
    resources[0].bytes[0] ^= 1;
    let mut lifecycle = InstallLifecycle::with_trusted_signature("signed");
    assert_eq!(
        lifecycle.clean_install(manifest, &resources, Vec::new()),
        Err(InstallError::ResourceHashMismatch)
    );
    assert_eq!(lifecycle.active_manifest(), None);
}

#[test]
fn resource_material_computes_sha256_from_bytes() {
    let material = ResourceMaterial::from_bytes("sample", "r1", b"abc".to_vec());
    assert_eq!(
        material.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn package_manifest_public_verifier_checks_signature_and_bytes() {
    let (manifest, resources) = package("1.0.0");
    manifest.verify(&resources, "signed").unwrap();
    assert_eq!(
        manifest.verify(&resources, "wrong"),
        Err(InstallError::SignatureMismatch)
    );
}

#[test]
fn interrupted_upgrade_rolls_back_without_losing_active_settings() {
    let (active, resources) = package("1.0.0");
    let (candidate, candidate_resources) = package("1.1.0");
    let mut lifecycle = InstallLifecycle::with_trusted_signature("signed");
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
    let mut lifecycle = InstallLifecycle::with_trusted_signature("signed");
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

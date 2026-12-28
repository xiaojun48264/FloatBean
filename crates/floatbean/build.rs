use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // The unoptimized Rune/Win32 overlay presentation path overflowed the
    // default 1 MiB UI-thread stack. Reserve address space, commit on demand.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo::rustc-link-arg-bin=floatbean=/STACK:16777216");
        println!("cargo::rerun-if-changed=floatbean.rc");
        println!("cargo::rerun-if-changed=../../assets/brand/FloatBean-white.ico");
        println!("cargo::rerun-if-env-changed=RC");
        println!("cargo::rerun-if-env-changed=WindowsSdkDir");
        let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("floatbean.res");
        let status = Command::new(resource_compiler())
            .args(["/nologo", "/fo"])
            .arg(&resource)
            .arg("floatbean.rc")
            .status()
            .expect("Windows SDK rc.exe is required to embed FloatBean-white.ico (or set RC)");
        assert!(status.success(), "compiling FloatBean-white.ico failed");
        println!("cargo::rustc-link-arg-bin=floatbean={}", resource.display());
    }
}

// Ordinary terminals may have the Windows SDK installed without rc.exe on PATH.
fn resource_compiler() -> PathBuf {
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    let sdk = env::var_os("WindowsSdkDir").map(PathBuf::from).or_else(|| {
        env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Windows Kits/10"))
    });
    sdk.and_then(|root| std::fs::read_dir(root.join("bin")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("x64/rc.exe"))
        .filter(|path| path.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into())
}

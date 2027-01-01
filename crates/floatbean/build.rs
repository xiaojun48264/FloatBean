use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source = "../fb-win/src/capture_macos.swift";
        println!("cargo::rerun-if-changed={source}");
        if cfg!(target_os = "macos") {
            let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
                "aarch64" => "arm64",
                "x86_64" => "x86_64",
                _ => panic!("unsupported macOS architecture"),
            };
            let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
            let helper = out.ancestors().nth(3).unwrap().join("floatbean-sck");
            let status = Command::new("xcrun")
                .args(["swiftc", "-O", "-parse-as-library", "-target"])
                .arg(format!("{arch}-apple-macosx14.0"))
                .args([source, "-o"])
                .arg(helper)
                .status()
                .expect("macOS capture requires Xcode with the macOS 14 SDK or newer");
            assert!(status.success(), "ScreenCaptureKit helper failed to build");
        } else {
            println!(
                "cargo::warning=Cross-check only. Build floatbean-sck on macOS before packaging."
            );
        }
    }
    // The unoptimized Rune/Win32 overlay presentation path overflowed the
    // default 1 MiB UI-thread stack. Reserve address space, commit on demand.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo::rustc-link-arg-bin=floatbean=/STACK:16777216");
        let brand = "../../assets/brand";
        println!("cargo::rerun-if-changed={brand}/FloatBean.rc");
        println!("cargo::rerun-if-changed={brand}/FloatBean-app.ico");
        println!("cargo::rerun-if-env-changed=RC");
        println!("cargo::rerun-if-env-changed=WindowsSdkDir");
        let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("floatbean.res");
        let status = Command::new(resource_compiler())
            .current_dir(brand)
            .args(["/nologo", "/fo"])
            .arg(&resource)
            .arg("FloatBean.rc")
            .status()
            .expect("Windows SDK rc.exe is required to embed FloatBean-app.ico (or set RC)");
        assert!(status.success(), "compiling FloatBean-app.ico failed");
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

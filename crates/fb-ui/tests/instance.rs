//! A separate test executable owns a disposable Rune instance name. Neither
//! process registers production shortcuts, shows a window or touches a live app.
#![cfg(windows)]
#[test]
fn second_process_forwards_to_the_only_primary() {
    const CHILD: &str = "FLOATBEAN_TEST_INSTANCE_ID";
    rune::url_schemes(std::iter::empty::<&str>());
    if let Ok(id) = std::env::var(CHILD) {
        assert!(!rune::single_instance(&id));
        return;
    }
    let id = format!("com.floatbean.test.{}", std::process::id());
    assert!(rune::single_instance(&id));
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "second_process_forwards_to_the_only_primary"])
        .env(CHILD, &id)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
}

use fb_language::client::{Client, Job, Outcome};
use fb_language::{Language, OcrTicket};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
#[test]
fn handshake_deadline_discards_queued_work_and_idle_worker_is_replaced() {
    let worker = TestWorker::new();
    let mut c = Client::new(worker.path());
    c.submit(job(7)).unwrap();
    let first = c.epoch();
    assert_eq!(
        c.poll_at(Instant::now() + Duration::from_secs(6)),
        Some((ticket(7), Outcome::Failed))
    );
    c.submit(job(8)).unwrap();
    assert_ne!(first, c.epoch());
    assert_eq!(poll(&mut c), (ticket(8), Outcome::Unavailable));
    let second = c.epoch();
    assert_eq!(c.poll_at(Instant::now() + Duration::from_secs(61)), None);
    c.submit(job(9)).unwrap();
    assert_ne!(second, c.epoch());
    assert_eq!(poll(&mut c), (ticket(9), Outcome::Unavailable));
}

fn ticket(job: u64) -> OcrTicket {
    OcrTicket::new(1, 7, 8, job)
}
fn job(id: u64) -> Job {
    Job::translate(
        ticket(id),
        Language::English,
        Language::Chinese,
        "1.0.0",
        "Hello",
    )
    .unwrap()
}
fn poll(c: &mut Client) -> (OcrTicket, Outcome) {
    let until = Instant::now() + Duration::from_secs(55);
    loop {
        if let Some(done) = c.poll() {
            return done;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "install language/hy-mt3 next to fb-language or set FLOATBEAN_TEST_WORKER to a staged worker"]
fn installed_hy_mt3_translates_both_directions_over_the_real_pipe() {
    let path = std::env::var_os("FLOATBEAN_TEST_WORKER")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_fb-language")));
    let mut client = Client::new(path);
    for (id, target, input) in [
        (
            11,
            Language::Chinese,
            "I like reading books in the library.",
        ),
        (12, Language::English, "请帮我打开窗户。"),
    ] {
        let request = Job::translate(
            ticket(id),
            Language::Auto,
            target,
            "hy-mt3-1.8b-ort-int4-v1",
            input,
        )
        .unwrap();
        client.submit(request).unwrap();
        let (route, outcome) = poll(&mut client);
        assert_eq!(route, ticket(id));
        let Outcome::Translated(text) = outcome else {
            panic!("Hy-MT3 {target}: {outcome:?}");
        };
        println!("{target} {text}");
        assert!(!text.contains(input));
        assert_eq!(fb_language::detect_language(&text), Some(target));
        assert!(client.supports_target(Language::Chinese));
        assert!(client.supports_target(Language::English));
    }
}
#[test]
fn real_child_reports_missing_direction_without_fabricating_a_translation() {
    let worker = TestWorker::new();
    let mut client = Client::new(worker.path());
    client.submit(job(1)).unwrap();
    assert_eq!(poll(&mut client), (ticket(1), Outcome::Unavailable));
    assert!(!client.supports_target(Language::Chinese));
    assert!(!client.supports_target(Language::English));
    let first = client.epoch();
    client.shutdown();
    client.submit(job(2)).unwrap();
    assert_ne!(first, client.epoch());
    assert_eq!(poll(&mut client), (ticket(2), Outcome::Unavailable));
}
#[test]
fn cancellation_does_not_publish_or_consume_next_job() {
    let worker = TestWorker::new();
    let mut client = Client::new(worker.path());
    client.submit(job(1)).unwrap();
    client.submit(job(2)).unwrap();
    client.submit(job(3)).unwrap();
    assert!(client.submit(job(4)).is_err());
    client.cancel(ticket(1));
    client.cancel(ticket(2));
    assert_eq!(poll(&mut client), (ticket(3), Outcome::Unavailable));
}

// Resource absence must not depend on what the developer installed beside Cargo's binary.
struct TestWorker(PathBuf);
impl TestWorker {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fb-child-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        let worker = Self(dir);
        std::fs::copy(env!("CARGO_BIN_EXE_fb-language"), worker.path()).unwrap();
        worker
    }
    fn path(&self) -> PathBuf {
        self.0
            .join(format!("fb-language{}", std::env::consts::EXE_SUFFIX))
    }
}
impl Drop for TestWorker {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[cfg(windows)]
#[test]
fn same_size_corruption_disables_both_directions_before_loading_dlls() {
    let worker = TestWorker::new();
    let root = worker.0.join("language/hy-mt3");
    for (name, size, _) in fb_language::translation::hy_mt3_files().unwrap() {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(path).unwrap().set_len(size).unwrap();
    }
    let mut client = Client::new(worker.path());
    client
        .submit(
            Job::translate(
                ticket(1),
                Language::English,
                Language::Chinese,
                fb_language::translation::HY_MT3_VERSION,
                "Hello",
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(poll(&mut client), (ticket(1), Outcome::Unavailable));
    assert!(client.ready());
    assert!(!client.supports_target(Language::Chinese));
    assert!(!client.supports_target(Language::English));
}

#[test]
#[ignore = "requires installed Hy-MT3 model"]
fn cancelled_cold_load_does_not_discard_immediate_retry() {
    let mut client = Client::new(
        std::env::var_os("FLOATBEAN_TEST_WORKER")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_fb-language"))),
    );
    let request = |id| {
        Job::translate(
            ticket(id),
            Language::English,
            Language::Chinese,
            fb_language::translation::HY_MT3_VERSION,
            "Please open the window.",
        )
        .unwrap()
    };
    client.submit(request(31)).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while !client.ready() {
        assert_eq!(client.poll(), None);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let first = client.epoch();
    client.cancel(ticket(31));
    client.submit(request(32)).unwrap();
    assert_eq!(
        client.poll_at(Instant::now() + Duration::from_secs(3)),
        None
    );
    assert_ne!(client.epoch(), first);
    let (route, outcome) = poll(&mut client);
    assert_eq!(route, ticket(32));
    assert!(matches!(outcome, Outcome::Translated(_)));
}

#[cfg(windows)]
#[test]
#[ignore = "requires the isolated Windows AppContainer test listener"]
fn container_denies_loopback() {
    let port: u16 = std::env::var("FLOATBEAN_PROBE_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let error = std::net::TcpStream::connect(addr).unwrap_err();
    std::process::exit(error.raw_os_error().unwrap_or(1));
}

#[cfg(windows)]
#[test]
#[ignore = "requires Test-WindowsOffline.ps1 to interrupt the disposable installed worker"]
fn interrupted_worker_drops_old_job_and_recovers() {
    let mut client = Client::new(PathBuf::from(
        std::env::var_os("FLOATBEAN_TEST_WORKER").unwrap(),
    ));
    let request = |id| {
        Job::translate(
            ticket(id),
            Language::English,
            Language::Chinese,
            fb_language::translation::HY_MT3_VERSION,
            "Please open the window.",
        )
        .unwrap()
    };
    client.submit(request(41)).unwrap();
    let epoch = client.epoch();
    assert_eq!(poll(&mut client), (ticket(41), Outcome::Failed));
    client.submit(request(42)).unwrap();
    assert_ne!(client.epoch(), epoch);
    assert!(matches!(poll(&mut client), (t, Outcome::Translated(_)) if t == ticket(42)));
    assert_eq!(client.poll(), None);
}

use fb_language::client::{Client, Job, Outcome};
use fb_language::{Language, OcrTicket};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
#[test]
fn handshake_deadline_discards_queued_work_and_idle_worker_is_replaced() {
    let mut c = Client::new(PathBuf::from(env!("CARGO_BIN_EXE_fb-language")));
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
        assert_ne!(text.trim(), input);
        assert_eq!(fb_language::detect_language(&text), Some(target));
        assert!(client.supports_target(Language::Chinese));
        assert!(client.supports_target(Language::English));
    }
}
#[test]
fn real_child_reports_missing_direction_without_fabricating_a_translation() {
    let mut client = Client::new(PathBuf::from(env!("CARGO_BIN_EXE_fb-language")));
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
    let mut client = Client::new(PathBuf::from(env!("CARGO_BIN_EXE_fb-language")));
    client.submit(job(1)).unwrap();
    client.submit(job(2)).unwrap();
    client.submit(job(3)).unwrap();
    assert!(client.submit(job(4)).is_err());
    client.cancel(ticket(1));
    client.cancel(ticket(2));
    assert_eq!(poll(&mut client), (ticket(3), Outcome::Unavailable));
}

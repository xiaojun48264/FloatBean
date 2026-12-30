//! Nonblocking control plane for the installed language worker. The desktop's
//! source ticket survives the mapping to a fresh pipe epoch for each child.
use super::{Language, OcrLine, OcrTicket, WireFrame, read_frame, write_frame};
use fb_wire::{
    HandshakePayload, MessageType, PROTOCOL_VERSION, PayloadError,
    decode_ocr_layout_result_payload, decode_translate_result_payload, encode_ocr_payload,
    encode_translate_request_payload,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

static NEXT_EPOCH: AtomicU32 = AtomicU32::new(1);

enum JobKind {
    Ocr,
    OcrLayout,
    Translate { target: u8, version: String },
}

pub struct Job {
    ticket: OcrTicket,
    kind: JobKind,
    bytes: Vec<u8>,
}
impl Job {
    pub fn ocr(
        ticket: OcrTicket,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Self, PayloadError> {
        Ok(Self {
            ticket,
            kind: JobKind::Ocr,
            bytes: encode_ocr_payload(width, height, pixels)?,
        })
    }
    pub fn ocr_layout(
        ticket: OcrTicket,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Self, PayloadError> {
        Ok(Self {
            ticket,
            kind: JobKind::OcrLayout,
            bytes: encode_ocr_payload(width, height, pixels)?,
        })
    }
    pub fn translate(
        ticket: OcrTicket,
        source: Language,
        target: Language,
        version: &str,
        text: &str,
    ) -> Result<Self, PayloadError> {
        let bytes = encode_translate_request_payload(
            source.wire_code(),
            target.wire_code(),
            ticket.revision,
            Some(version),
            text,
        )?;
        Ok(Self {
            ticket,
            kind: JobKind::Translate {
                target: target.wire_code(),
                version: version.into(),
            },
            bytes,
        })
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Recognized(String),
    RecognizedLines(Vec<OcrLine>),
    Translated(String),
    Unavailable,
    Failed,
    Timeout,
}
struct Packet(MessageType, OcrTicket, Vec<u8>);
struct Worker {
    child: Child,
    tx: SyncSender<Packet>,
    rx: Receiver<WireFrame>,
    capabilities: Option<HandshakePayload>,
    model_loaded: bool,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Worker {
    fn start(path: &std::path::Path, epoch: u32) -> std::io::Result<Self> {
        if !path.is_absolute() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let mut command = Command::new(path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, requests) = sync_channel::<Packet>(2);
        let (responses, rx) = sync_channel(2);
        let worker = Self {
            child,
            tx,
            rx,
            capabilities: None,
            model_loaded: false,
        };
        thread::Builder::new()
            .name("language-read".into())
            .spawn(move || {
                while let Ok(Some(frame)) = read_frame(&mut stdout, Some(epoch), true) {
                    if responses.send(frame).is_err() {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("language-write".into())
            .spawn(move || {
                let hello = HandshakePayload::new(PROTOCOL_VERSION, epoch, true, true).encode();
                if write_frame(&mut stdin, MessageType::Handshake, epoch, 0, 0, 0, &hello).is_err()
                {
                    return;
                }
                while let Ok(Packet(kind, t, data)) = requests.recv() {
                    if write_frame(&mut stdin, kind, epoch, t.session, t.revision, t.job, &data)
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(worker)
    }
}

pub struct Client {
    path: PathBuf,
    worker: Option<Worker>,
    epoch: u32,
    pending: VecDeque<Job>,
    active: Option<Job>,
    cancelling: bool,
    deadline: Instant,
    results: VecDeque<(OcrTicket, Outcome)>,
}
impl Client {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            worker: None,
            epoch: 0,
            pending: VecDeque::new(),
            active: None,
            cancelling: false,
            deadline: Instant::now(),
            results: VecDeque::new(),
        }
    }
    pub fn installed() -> std::io::Result<Self> {
        Ok(Self::new(
            std::env::current_exe()?.with_file_name("fb-language.exe"),
        ))
    }
    pub fn supports_target(&self, target: Language) -> bool {
        self.worker
            .as_ref()
            .and_then(|w| w.capabilities)
            .is_some_and(|caps| caps.supports_translation_direction(target.wire_code()))
    }
    pub fn ready(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|w| w.capabilities.is_some())
    }
    pub fn epoch(&self) -> u32 {
        self.epoch
    }
    pub fn submit(&mut self, job: Job) -> std::io::Result<()> {
        if self.results.iter().any(|(t, _)| *t == job.ticket)
            || self.pending.len() + usize::from(self.active.is_some()) >= 3
            || self
                .pending
                .iter()
                .chain(&self.active)
                .any(|j| j.ticket == job.ticket)
        {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        if self.worker.is_none() {
            self.start_worker()?;
        }
        self.pending.push_back(job);
        self.dispatch();
        Ok(())
    }
    fn start_worker(&mut self) -> std::io::Result<()> {
        self.epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
        self.worker = Some(Worker::start(&self.path, self.epoch)?);
        self.deadline = Instant::now() + Duration::from_secs(5);
        Ok(())
    }
    pub fn shutdown(&mut self) {
        self.worker = None;
        self.pending.clear();
        self.active = None;
        self.cancelling = false;
        self.results.clear();
    }
    fn fail(&mut self) {
        self.worker = None;
        if let Some(job) = self.active.take()
            && !self.cancelling
        {
            self.results.push_back((job.ticket, Outcome::Failed));
        }
        // A synchronous model load can outlast the cancel deadline. Only
        // restart for unsent work. Never replay the cancelled active job.
        if std::mem::take(&mut self.cancelling)
            && !self.pending.is_empty()
            && self.start_worker().is_ok()
        {
            return;
        }
        for job in self.pending.drain(..) {
            self.results.push_back((job.ticket, Outcome::Failed));
        }
    }
    pub fn cancel(&mut self, t: OcrTicket) {
        self.results.retain(|(ticket, _)| *ticket != t);
        self.pending.retain(|j| j.ticket != t);
        if self.active.as_ref().is_some_and(|j| j.ticket == t) && !self.cancelling {
            self.cancelling = true;
            self.deadline = Instant::now() + Duration::from_secs(2);
            if !self.send(Packet(MessageType::Cancel, t, vec![])) {
                self.fail();
            }
        }
    }
    fn send(&self, packet: Packet) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|w| w.tx.try_send(packet).is_ok())
    }
    fn dispatch(&mut self) {
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let Some(caps) = worker.capabilities else {
            return;
        };
        if self.active.is_some() {
            return;
        }
        while let Some(mut job) = self.pending.pop_front() {
            let (available, kind, secs) = match &job.kind {
                JobKind::Translate { target, .. } => (
                    caps.supports_translation_direction(*target),
                    MessageType::Translate,
                    // Both directions share the same lazily loaded model. The first
                    // translation also pays for verification and the 30s cold load.
                    if worker.model_loaded { 15 } else { 30 + 15 },
                ),
                JobKind::Ocr => (caps.supports_ocr, MessageType::Ocr, 10),
                JobKind::OcrLayout => (caps.supports_ocr, MessageType::OcrLayout, 10),
            };
            if !available {
                self.results.push_back((job.ticket, Outcome::Unavailable));
                continue;
            }
            let packet = Packet(kind, job.ticket, std::mem::take(&mut job.bytes));
            self.active = Some(job);
            self.deadline = Instant::now() + Duration::from_secs(secs);
            if !self.send(packet) {
                self.fail();
            }
            return;
        }
        self.deadline = Instant::now() + Duration::from_secs(60);
    }
    fn receive(&mut self, frame: WireFrame) -> Option<()> {
        let h = frame.header;
        let route = (h.session, h.revision, h.job);
        let w = self.worker.as_mut()?;
        if w.capabilities.is_none() {
            if h.message_type != MessageType::Handshake || route != (0, 0, 0) {
                return None;
            }
            let caps = HandshakePayload::decode(&frame.payload).ok()?;
            if caps.protocol_version != PROTOCOL_VERSION || caps.epoch != self.epoch {
                return None;
            }
            w.capabilities = Some(caps);
        } else {
            let Some(job) = self.active.as_ref() else {
                return Some(());
            };
            let t = job.ticket;
            if route != (t.session, t.revision, t.job) {
                return Some(());
            }
            if self.cancelling {
                // Drain the terminal result as well as the ordered cancel ack.
                if h.message_type != MessageType::CancelAck {
                    return Some(());
                }
                self.cancelling = false;
            } else {
                let outcome = match h.message_type {
                    MessageType::Error
                        if matches!(job.kind, JobKind::Translate { .. })
                            && frame.payload == 1u16.to_le_bytes() =>
                    {
                        // A failed integrity check affects both directions, but OCR
                        // remains available on this worker and can drain the queue.
                        let caps = w.capabilities?;
                        w.capabilities = Some(HandshakePayload::new(
                            PROTOCOL_VERSION,
                            self.epoch,
                            caps.supports_ocr,
                            false,
                        ));
                        Outcome::Unavailable
                    }
                    MessageType::Error => Outcome::Failed,
                    MessageType::Result => match &job.kind {
                        JobKind::Ocr => Outcome::Recognized(String::from_utf8(frame.payload).ok()?),
                        JobKind::OcrLayout => {
                            let lines = decode_ocr_layout_result_payload(&frame.payload)
                                .ok()?
                                .into_iter()
                                .map(|line| OcrLine {
                                    x: line.x,
                                    y: line.y,
                                    width: line.width,
                                    height: line.height,
                                    text: line.text.to_owned(),
                                })
                                .collect();
                            Outcome::RecognizedLines(lines)
                        }
                        JobKind::Translate { target, version } => {
                            let r = decode_translate_result_payload(&frame.payload).ok()?;
                            if r.target != *target
                                || r.input_version != t.revision
                                || r.resource_version != version
                            {
                                return None;
                            }
                            w.model_loaded = true;
                            Outcome::Translated(r.text.to_owned())
                        }
                    },
                    _ => return None,
                };
                self.results.push_back((t, outcome));
            }
            self.active = None;
        }
        self.dispatch();
        Some(())
    }
    pub fn poll(&mut self) -> Option<(OcrTicket, Outcome)> {
        self.poll_at(Instant::now())
    }
    /// Advance the worker watchdog using a monotonic host timestamp.
    pub fn poll_at(&mut self, now: Instant) -> Option<(OcrTicket, Outcome)> {
        if self.worker.is_some() && now >= self.deadline {
            if let Some(job) = &self.active
                && !self.cancelling
            {
                let t = job.ticket;
                self.cancel(t);
                self.results.push_back((t, Outcome::Timeout));
            } else {
                self.fail();
            }
        }
        if let Some(w) = &self.worker {
            match w.rx.try_recv() {
                Ok(frame) => {
                    if self.receive(frame).is_none() {
                        self.fail();
                    }
                }
                Err(TryRecvError::Disconnected) => self.fail(),
                Err(TryRecvError::Empty) => {}
            }
        }
        self.results.pop_front()
    }
}

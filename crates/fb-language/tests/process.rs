mod common;
use std::io::Write;
use std::process::{Command, Stdio};

use fb_wire::{
    FrameHeader, HEADER_LEN, HandshakePayload, MessageType, OcrLinePayload, PROTOCOL_VERSION,
    decode_ocr_layout_result_payload, decode_translate_result_payload, encode_ocr_payload,
    encode_translate_request_payload,
};

fn frame(
    message_type: MessageType,
    epoch: u32,
    session: u64,
    revision: u64,
    job: u64,
    payload: &[u8],
) -> Vec<u8> {
    let header = FrameHeader::routed(
        message_type,
        0,
        payload.len() as u32,
        epoch,
        session,
        revision,
        job,
    )
    .unwrap();
    let mut bytes = Vec::with_capacity(HEADER_LEN + payload.len());
    bytes.extend_from_slice(&header.encode());
    bytes.extend_from_slice(payload);
    bytes
}

fn run(input: Vec<u8>) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fb-language"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&input).unwrap();
    child.wait_with_output().unwrap()
}

fn fixture(input: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    fb_language::run_language_process_with_service(
        input.as_slice(),
        &mut out,
        fb_language::DeterministicRecognizer,
        Some(common::service()),
    )
    .unwrap();
    out
}

fn read_frames(bytes: &[u8]) -> Vec<(FrameHeader, Vec<u8>)> {
    let mut result = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let header_bytes = &bytes[offset..offset + HEADER_LEN];
        let payload_len = u32::from_le_bytes(header_bytes[8..12].try_into().unwrap()) as usize;
        let header = FrameHeader::decode(header_bytes, payload_len).unwrap();
        let start = offset + HEADER_LEN;
        let end = start + payload_len;
        result.push((header, bytes[start..end].to_vec()));
        offset = end;
    }
    result
}

#[test]
fn fixture_handshakes_recognizes_and_acknowledges_cancel() {
    let epoch = 7;
    let handshake = HandshakePayload::new(PROTOCOL_VERSION, epoch, true, false).encode();
    let crop = encode_ocr_payload(1, 1, &[1, 2, 3, 255]).unwrap();
    let mut input = frame(MessageType::Handshake, epoch, 0, 0, 0, &handshake);
    input.extend(frame(MessageType::Ocr, epoch, 11, 4, 17, &crop));
    input.extend(frame(MessageType::Cancel, epoch, 11, 4, 18, &[]));

    let frames = read_frames(&fixture(input));
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0].0.message_type, MessageType::Handshake);
    assert_eq!(HandshakePayload::decode(&frames[0].1).unwrap().epoch, epoch);
    assert_eq!(frames[1].0.message_type, MessageType::Result);
    assert_eq!(
        String::from_utf8(frames[1].1.clone()).unwrap(),
        "offline-ocr-1x1"
    );
    assert_eq!(frames[1].0.job, 17);
    assert_eq!(frames[2].0.message_type, MessageType::CancelAck);
    assert_eq!(frames[2].0.job, 18);
}

#[test]
fn process_exits_on_a_bad_frame_without_writing_diagnostics_to_stdout() {
    let mut input = frame(
        MessageType::Handshake,
        7,
        0,
        0,
        0,
        &HandshakePayload::new(PROTOCOL_VERSION, 7, true, false).encode(),
    );
    input[0] = b'X';
    let output = run(input);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("language_process"));
}

#[test]
fn fixture_returns_an_empty_result_for_a_blank_crop() {
    let epoch = 7;
    let handshake = HandshakePayload::new(PROTOCOL_VERSION, epoch, true, false).encode();
    let crop = encode_ocr_payload(1, 1, &[0, 0, 0, 0]).unwrap();
    let mut input = frame(MessageType::Handshake, epoch, 0, 0, 0, &handshake);
    input.extend(frame(MessageType::Ocr, epoch, 1, 1, 1, &crop));
    let frames = read_frames(&fixture(input));
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1].0.message_type, MessageType::Result);
    assert!(frames[1].1.is_empty());
}

#[test]
fn fixture_translates_english_to_chinese_and_returns_route_fields() {
    let epoch = 7;
    let handshake = HandshakePayload::new(PROTOCOL_VERSION, epoch, true, true).encode();
    let translate = encode_translate_request_payload(2, 1, 42, Some("1.0.0"), "Hello").unwrap();
    let input = [
        frame(MessageType::Handshake, epoch, 0, 0, 0, &handshake),
        frame(MessageType::Translate, epoch, 4, 5, 6, &translate),
    ]
    .concat();
    let frames = read_frames(&fixture(input));
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1].0.message_type, MessageType::Result);
    assert_eq!(frames[1].0.session, 4);
    assert_eq!(frames[1].0.revision, 5);
    assert_eq!(frames[1].0.job, 6);
    let result = decode_translate_result_payload(&frames[1].1).unwrap();
    assert_eq!(result.target, 1);
    assert_eq!(result.input_version, 42);
    assert_eq!(result.resource_version, "1.0.0");
    assert_eq!(result.text, "你好");
}

#[test]
fn bad_epoch_is_rejected_before_reading_ocr_prefix() {
    let mut bytes = frame(
        MessageType::Handshake,
        7,
        0,
        0,
        0,
        &HandshakePayload::new(PROTOCOL_VERSION, 7, true, true).encode(),
    );
    bytes.extend(
        FrameHeader::routed(MessageType::Ocr, 0, 64000008, 8, 1, 2, 3)
            .unwrap()
            .encode(),
    );
    let result = run(bytes);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("wrong_epoch"));
}
#[test]
fn installed_process_echoes_handshake_and_cancel() {
    let mut bytes = frame(
        MessageType::Handshake,
        7,
        0,
        0,
        0,
        &HandshakePayload::new(PROTOCOL_VERSION, 7, true, true).encode(),
    );
    bytes.extend(frame(MessageType::Cancel, 7, 1, 2, 3, &[]));
    let result = run(bytes);
    assert!(result.status.success());
    let frames = read_frames(&result.stdout);
    assert_eq!(frames.len(), 2);
    assert_eq!(HandshakePayload::decode(&frames[0].1).unwrap().epoch, 7);
    assert_eq!(frames[1].0.message_type, MessageType::CancelAck);
    assert_eq!(frames[1].0.job, 3);
}

#[test]
fn fixture_round_trips_ocr_layout_lines_with_exact_coordinates() {
    struct LayoutRecognizer(Vec<fb_language::OcrLine>);
    impl fb_language::Recognizer for LayoutRecognizer {
        fn recognize(
            &mut self,
            _crop: &fb_language::MaskedCrop,
        ) -> Result<String, fb_language::OcrFailure> {
            Ok(String::new())
        }
        fn recognize_lines(
            &mut self,
            _crop: &fb_language::MaskedCrop,
        ) -> Result<Vec<fb_language::OcrLine>, fb_language::OcrFailure> {
            Ok(self.0.clone())
        }
    }

    let epoch = 11;
    let handshake = HandshakePayload::new(PROTOCOL_VERSION, epoch, true, false).encode();
    let crop = encode_ocr_payload(2, 2, &[255; 16]).unwrap();
    let mut input = frame(MessageType::Handshake, epoch, 0, 0, 0, &handshake);
    input.extend(frame(MessageType::OcrLayout, epoch, 9, 10, 12, &crop));

    let expected_lines = vec![
        fb_language::OcrLine {
            x: 12,
            y: 34,
            width: 120,
            height: 24,
            text: "Hello".into(),
        },
        fb_language::OcrLine {
            x: 14,
            y: 64,
            width: 88,
            height: 22,
            text: "浮豆".into(),
        },
    ];
    let mut out = Vec::new();
    fb_language::run_language_process_with_service(
        input.as_slice(),
        &mut out,
        LayoutRecognizer(expected_lines),
        None::<fb_language::TranslationService<fb_language::DeterministicTranslator>>,
    )
    .unwrap();

    let frames = read_frames(&out);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1].0.message_type, MessageType::Result);
    assert_eq!(frames[1].0.session, 9);
    assert_eq!(frames[1].0.revision, 10);
    assert_eq!(frames[1].0.job, 12);
    let decoded = decode_ocr_layout_result_payload(&frames[1].1).unwrap();
    assert_eq!(
        decoded,
        vec![
            OcrLinePayload {
                x: 12,
                y: 34,
                width: 120,
                height: 24,
                text: "Hello",
            },
            OcrLinePayload {
                x: 14,
                y: 64,
                width: 88,
                height: 22,
                text: "浮豆",
            },
        ]
    );
}

//! 浮豆架构参考模型。时间单位为毫秒，调用者提供单调时钟。
//! 此文件不访问操作系统、网络、屏幕或业务文件。
#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Island {
	#[default]
	Compact,
	Armed(u64),
	Expanded,
	Leaving(u64),
	AwaitLeave,
}

#[derive(Clone, Copy)]
pub enum Event {
	Enter,
	Leave,
	Escape,
	Tick,
}

impl Island {
	// 仅表示默认的悬停路径。每次回调检查当前状态所带的期限。
	pub fn step(self, event: Event, at: u64) -> Self {
		use Event::*;
		use Island::*;
		match (self, event) {
			(Compact, Enter) => Armed(at.saturating_add(300)),
			(Armed(_) | AwaitLeave, Leave) => Compact,
			(Armed(deadline), Tick) if at >= deadline => Expanded,
			(Expanded, Leave) => Leaving(at.saturating_add(450)),
			(Leaving(_), Enter) => Expanded,
			(Leaving(deadline), Tick) if at >= deadline => Compact,
			(Expanded | Armed(_), Escape) => AwaitLeave,
			(Leaving(_), Escape) => Compact,
			_ => self,
		}
	}
}

#[derive(Default)]
pub struct Visibility {
	pub user_hidden: bool,
	pub auto_fullscreen: bool,
	pub temporary_reveal: bool,
	pub locked: bool,
	pub capturing: bool,
}

impl Visibility {
	pub fn visible(&self) -> bool {
		!self.user_hidden && !self.locked && !self.capturing
			&& (!self.auto_fullscreen || self.temporary_reveal)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
	pub generation: u64,
	pub end_ms: u64,
	pub value: Option<u64>,
}

// 示例针对一条指标序列。保留空洞，复制已发布前缀，拒绝跨设备和未来值。
pub fn freeze(points: &[Sample], generation: u64, t: u64) -> Vec<Sample> {
	points.iter().copied().filter(|s| {
		s.generation == generation
			&& t.checked_sub(s.end_ms).is_some_and(|age| age < 60_000)
	}).collect()
}

pub fn bytes_per_second(before: u64, after: u64, elapsed_ms: u64) -> Option<f64> {
	if elapsed_ms == 0 { return None; }
	Some(after.checked_sub(before)? as f64 * 1000.0 / elapsed_ms as f64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
	pub epoch: u32,
	pub session: u64,
	pub revision: u64,
	pub job: u64,
}

#[derive(Default)]
pub struct ResultGate {
	pub current: Option<Ticket>,
	pub grant: Option<Ticket>,
}

impl ResultGate {
	pub fn invalidate(&mut self) {
		self.current = None;
		self.grant = None;
	}

	pub fn consume_grant(&mut self, ticket: Ticket) -> bool {
		if self.current != Some(ticket) || self.grant != Some(ticket) { return false; }
		self.grant = None;
		true
	}

	pub fn complete(&mut self, ticket: Ticket) -> bool {
		if self.current != Some(ticket) { return false; }
		self.invalidate();
		true
	}
}

pub struct HideBarrier {
	pub session: u64,
	pub waiting: u64,
	pub closed: bool,
}

impl HideBarrier {
	// 位图中的一位对应本次隐藏清单内的一个窗口，重复或过期回执无效。
	pub fn ack(&mut self, session: u64, slot: u32) -> bool {
		if self.closed || session != self.session || slot >= 64 { return false; }
		let bit = 1_u64 << slot;
		if self.waiting & bit == 0 { return false; }
		self.waiting &= !bit;
		if self.waiting != 0 { return false; }
		self.closed = true;
		true
	}
}

pub const IMAGE_LIMIT: u32 = 64 * 1024 * 1024;
pub const TEXT_LIMIT: u32 = 256 * 1024;
pub const HEADER_LEN: usize = 40;

// 仅供测试说明请求方向的 OCR(2)、翻译(3)、取消(4)；其余控制帧走独立分支。
pub fn request_len(header: &[u8], epoch: u32) -> Option<u32> {
	if header.len() != HEADER_LEN || &header[..4] != b"FBL1"
		|| header[4..6] != 1_u16.to_le_bytes() || header[7] != 0
		|| header[12..16] != epoch.to_le_bytes() { return None; }
	let n = u32::from_le_bytes(header[8..12].try_into().ok()?);
	match header[6] {
		2 if (12..=IMAGE_LIMIT + 8).contains(&n) => Some(n),
		3 if (1..=TEXT_LIMIT).contains(&n) => Some(n),
		4 if n == 0 => Some(n),
		_ => None,
	}
}

pub fn fits_rgba(width: u32, height: u32, announced: u32) -> bool {
	if width == 0 || height == 0 || width > 8192 || height > 8192 { return false; }
	width.checked_mul(height).and_then(|n| n.checked_mul(4))
		.is_some_and(|n| n <= IMAGE_LIMIT && n + 8 == announced)
}

pub fn redacted_copy(pixels: &[[u8; 4]], mask: &[bool]) -> Option<Vec<[u8; 4]>> {
	if pixels.len() != mask.len() { return None; }
	Some(pixels.iter().zip(mask).map(|(p, cover)| {
		if *cover { [0, 0, 0, 255] } else { *p }
	}).collect())
}

/// 每个元素对应一张卡的一个完整引擎读数。缺口不能冒充整卡空闲。
pub fn busiest(engines: &[Option<u8>]) -> Option<u8> {
	if engines.iter().any(|n| n.is_none_or(|x| x > 100)) { return None; }
	engines.iter().flatten().copied().max()
}

#[derive(Default)]
pub struct Slots {
	running: Option<Ticket>,
	waiting: std::collections::VecDeque<Ticket>,
}

impl Slots {
	pub fn admit(&mut self, ticket: Ticket) -> bool {
		if self.running == Some(ticket) || self.waiting.contains(&ticket) { return false; }
		if self.running.is_none() { self.running = Some(ticket); }
		else if self.waiting.len() < 2 { self.waiting.push_back(ticket); }
		else { return false; }
		true
	}

	pub fn release(&mut self, ticket: Ticket) -> bool {
		if self.running != Some(ticket) { return false; }
		self.running = self.waiting.pop_front();
		true
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use Event::*;
	use Island::*;
	const A: Ticket = Ticket { epoch: 2, session: 7, revision: 4, job: 17 };

	#[test]
	fn busiest_engine_does_not_add_percentages() {
		assert_eq!(busiest(&[Some(32), Some(64)]), Some(64));
		assert_eq!(busiest(&[Some(0)]), Some(0));
		assert_eq!(busiest(&[None, Some(3)]), None);
		assert_eq!(busiest(&[]), None);
	}

	#[test]
	fn one_running_two_queued() {
		let mut slots = Slots::default();
		let b = Ticket { job: 18, ..A };
		let c = Ticket { job: 19, ..A };
		let d = Ticket { job: 20, ..A };
		assert!(slots.admit(A) && slots.admit(b) && slots.admit(c));
		assert!(!slots.admit(d));
		assert!(!slots.release(b));
		assert!(slots.release(A) && slots.admit(d));
		assert_eq!(slots.running, Some(b));
		assert!(!slots.release(A));
	}

	#[test]
	fn temporary_reveal_does_not_override_lock_or_capture() {
		let mut v = Visibility { auto_fullscreen: true, ..Default::default() };
		assert!(!v.visible());
		v.temporary_reveal = true;
		assert!(v.visible());
		v.locked = true;
		assert!(!v.visible());
		v.locked = false;
		v.capturing = true;
		assert!(!v.visible());
	}

	#[test]
	fn hover_threshold_and_cancel() {
		let s = Compact.step(Enter, 20);
		assert_eq!(s.step(Tick, 319), Armed(320));
		assert_eq!(s.step(Tick, 320), Expanded);
		assert_eq!(s.step(Leave, 270).step(Tick, 320), Compact);
	}

	#[test]
	fn reentry_ignores_old_deadline() {
		let s = Expanded.step(Leave, 100).step(Enter, 300).step(Leave, 425);
		assert_eq!(s.step(Tick, 550), Leaving(875));
		assert_eq!(s.step(Tick, 874), Leaving(875));
		assert_eq!(s.step(Tick, 875), Compact);
	}

	#[test]
	fn escape_requires_leave() {
		let s = Expanded.step(Escape, 2).step(Enter, 3).step(Tick, 400);
		assert_eq!(s, AwaitLeave);
		assert_eq!(s.step(Leave, 401).step(Enter, 402), Armed(702));
		assert_eq!(Expanded.step(Leave, 5).step(Escape, 6), Compact);
	}

	#[test]
	fn hide_reasons_are_independent() {
		let mut v = Visibility { user_hidden: true, auto_fullscreen: true, ..Default::default() };
		v.auto_fullscreen = false;
		assert!(!v.visible());
		v.user_hidden = false;
		v.capturing = true;
		v.locked = true;
		v.capturing = false;
		v.temporary_reveal = true;
		assert!(!v.visible());
		v.locked = false;
		assert!(v.visible());
	}

	#[test]
	fn snapshot_is_open_left_closed_right() {
		let mut points = (0..=65).map(|s| Sample {
			generation: 7, end_ms: s * 1000, value: Some(s),
		}).collect::<Vec<_>>();
		let snap = freeze(&points, 7, 64_000);
		points.clear();
		assert_eq!(snap.len(), 60);
		assert_eq!(snap[0].value, Some(5));
		assert_eq!(snap.last().unwrap().value, Some(64));
	}

	#[test]
	fn zero_gap_and_new_device_are_distinct() {
		let points = [
			Sample { generation: 1, end_ms: 0, value: Some(0) },
			Sample { generation: 1, end_ms: 2000, value: None },
			Sample { generation: 2, end_ms: 3000, value: Some(100) },
		];
		assert_eq!(freeze(&points, 1, 4000), points[..2]);
		assert_eq!(freeze(&points, 2, 2500), vec![]);
	}

	#[test]
	fn rates_use_real_elapsed_time() {
		assert_eq!(bytes_per_second(100, 3_000_100, 1500), Some(2_000_000.0));
		assert_eq!(bytes_per_second(4, 4, 10), Some(0.0));
		assert_eq!(bytes_per_second(4, 0, 100), None);
		assert_eq!(bytes_per_second(0, 4, 0), None);
	}

	#[test]
	fn stale_response_does_not_erase_new_result() {
		for stale in [Ticket { epoch: 1, ..A }, Ticket { session: 2, ..A },
			Ticket { revision: 3, ..A }, Ticket { job: 16, ..A }] {
			let mut gate = ResultGate { current: Some(A), grant: None };
			assert!(!gate.complete(stale));
			assert!(gate.complete(A));
			assert!(!gate.complete(A));
		}
	}

	#[test]
	fn consent_is_version_bound_and_single_use() {
		let mut g = ResultGate { current: Some(A), grant: Some(A) };
		assert!(!g.consume_grant(Ticket { revision: 5, ..A }));
		assert!(g.consume_grant(A));
		assert!(!g.consume_grant(A));
		g.grant = Some(A);
		g.invalidate();
		assert!(!g.consume_grant(A));
		assert!(!g.complete(A));
	}

	#[test]
	fn hide_barrier_rejects_late_and_duplicate_ack() {
		let mut b = HideBarrier { session: 8, waiting: 0b101, closed: false };
		assert!(!b.ack(7, 2));
		assert!(!b.ack(8, 0));
		assert!(!b.ack(8, 0));
		assert!(!b.ack(8, 63));
		assert!(b.ack(8, 2));
		assert!(!b.ack(8, 2));
	}

	#[test]
	fn timeout_never_captures_late() {
		let mut b = HideBarrier { session: 8, waiting: 1, closed: false };
		b.closed = true;
		assert!(!b.ack(8, 0));
	}

	fn request(op: u8, n: u32) -> [u8; HEADER_LEN] {
		let mut h = [0; HEADER_LEN];
		h[..4].copy_from_slice(b"FBL1");
		h[4] = 1;
		h[6] = op;
		h[8..12].copy_from_slice(&n.to_le_bytes());
		h[12..16].copy_from_slice(&2_u32.to_le_bytes());
		h
	}

	#[test]
	fn reject_bad_frames_before_allocation() {
		let good = request(3, TEXT_LIMIT);
		assert_eq!(request_len(&good, 2), Some(TEXT_LIMIT));
		assert_eq!(request_len(&good[..39], 2), None);
		assert_eq!(request_len(&good, 3), None);
		for idx in [0, 4, 7] {
			let mut bad = good;
			bad[idx] ^= 1;
			assert_eq!(request_len(&bad, 2), None);
		}
		for (op, length) in [(3, TEXT_LIMIT + 1), (2, u32::MAX), (4, 1), (255, 0)] {
			assert_eq!(request_len(&request(op, length), 2), None);
		}
	}

	#[test]
	fn image_shape_matches_announced_bytes() {
		assert!(fits_rgba(3840, 2160, 33_177_608));
		assert!(fits_rgba(4096, 4096, IMAGE_LIMIT + 8));
		assert!(!fits_rgba(4096, 4097, IMAGE_LIMIT + 8));
		assert!(!fits_rgba(10, 2, 80));
		assert!(!fits_rgba(0, 1, 8));
		assert!(!fits_rgba(u32::MAX, u32::MAX, 12));
	}

	#[test]
	fn covered_pixels_cannot_be_recovered_from_copy() {
		let a = [[17, 35, 60, 0], [100, 80, 60, 255]];
		let b = [[8, 3, 2, 120], a[1]];
		let mask = [true, false];
		let out = redacted_copy(&a, &mask).unwrap();
		assert_eq!(out, redacted_copy(&b, &mask).unwrap());
		assert_eq!(out[0], [0, 0, 0, 255]);
		assert_eq!(out[1], a[1]);
		assert!(redacted_copy(&a, &[false]).is_none());
	}
}

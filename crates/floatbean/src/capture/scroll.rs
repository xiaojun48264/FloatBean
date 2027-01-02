//! Scroll one bound window from the existing desktop worker. Wheel bursts
//! are paced by capture acknowledgements, never by blocking the UI thread.
use super::*;
use fb_image::{ScrollStitch, StitchResult};
use fb_ui::{ScrollAction, ScrollPreview};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

#[derive(Debug)]
struct PendingInput {
    issued: Instant,
    permit: Arc<AtomicBool>,
    result: mpsc::Receiver<Option<i64>>,
}

#[derive(Debug)]
pub(crate) struct ScrollSession {
    stream: Option<fb_win::WindowStream>,
    viewport: Option<(RectPx, (u32, u32))>,
    manual_since: Option<Instant>,
    manual_until: Option<Instant>,
    shield: Option<(Instant, Arc<AtomicBool>)>,
    aligned: bool,
    finish_requested: Option<Instant>,
    stitch: ScrollStitch,
    pub(crate) preview: ScrollPreview,
    queued: u8,
    queued_upward: bool,
    sent_at: Option<Instant>,
    read_after: Instant,
    latest: Option<DesktopFrame>,
    finishing: bool,
    pub(crate) permit: Arc<AtomicBool>,
    input: Option<PendingInput>,
    stamp: Option<i64>,
    last_change: Instant,
    refreshed: bool,
}

/// Anchor to the frontmost window at the center of the intended scroller.
/// A floating toolbar touching one corner must not become the scroll target.
/// Clip the shared viewport to the actual frame (e.g. a maximized browser
/// with a taskbar below it). Never look through the window at the center.
fn scroll_region(
    crop: RectPx,
    windows: impl Iterator<Item = RectPx>,
) -> Result<(usize, RectPx), &'static str> {
    if crop.width < 16 || crop.height < 24 {
        return Err("选区太小，请框选更大的网页正文区域");
    }
    let cx = i64::from(crop.x) + i64::from(crop.width) / 2;
    let cy = i64::from(crop.y) + i64::from(crop.height) / 2;
    let mut foreground = Vec::new();
    for (index, b) in windows.enumerate() {
        let left = b.x.max(crop.x);
        let top = b.y.max(crop.y);
        let right =
            (i64::from(b.x) + i64::from(b.width)).min(i64::from(crop.x) + i64::from(crop.width));
        let bottom =
            (i64::from(b.y) + i64::from(b.height)).min(i64::from(crop.y) + i64::from(crop.height));
        if right <= i64::from(left) || bottom <= i64::from(top) {
            continue;
        }
        let width = (right - i64::from(left)) as u32;
        let height = (bottom - i64::from(top)) as u32;
        let area = u64::from(width) * u64::from(height);
        if !(i64::from(left)..right).contains(&cx) || !(i64::from(top)..bottom).contains(&cy) {
            foreground.push((left, top, right, bottom));
            continue;
        }
        // Measure obstructions only inside the final clipped viewport. The
        // taskbar often intersects the original selection but not the page.
        let covered = foreground
            .into_iter()
            .map(|(l, t, r, b)| {
                let w = (right.min(r) - i64::from(left.max(l))).max(0);
                let h = (bottom.min(b) - i64::from(top.max(t))).max(0);
                w as u64 * h as u64
            })
            .fold(0u64, u64::saturating_add);
        if covered > area / 10 {
            return Err("选区被其他窗口遮挡，请移开遮挡后重新取景");
        }
        if width < 16
            || height < 24
            || width < crop.width - crop.width / 8
            || height < crop.height - crop.height / 8
        {
            return Err("选区跨过多个窗口，请在浏览器内框选网页正文");
        }
        return Ok((index, RectPx::new(left, top, width, height)));
    }
    Err("未找到选区中心的窗口，请重新取景")
}

impl ScrollSession {
    fn new(stream: Option<fb_win::WindowStream>, stitch: ScrollStitch) -> Self {
        let preview = ScrollPreview {
            crop: stitch.crop(true),
            auto_crop: true,
            automatic: false,
            upward: false,
            status: "在框内滚动原页面 · 点击会操作原窗口 · 空格自动滚动",
        };
        Self {
            stream,
            viewport: None,
            manual_since: None,
            manual_until: None,
            shield: None,
            aligned: true,
            finish_requested: None,
            stitch,
            preview,
            queued: 0,
            queued_upward: false,
            sent_at: None,
            read_after: Instant::now(),
            latest: None,
            finishing: false,
            permit: Arc::new(AtomicBool::new(true)),
            input: None,
            stamp: None,
            last_change: Instant::now(),
            refreshed: false,
        }
    }

    pub(crate) fn viewport(&self) -> Option<(RectPx, (u32, u32))> {
        self.viewport
            .filter(|_| self.stream.is_some() && !self.finishing)
    }

    /// One input owner at a time. A step reserves the viewport immediately,
    /// including the preflight and the final repaint after an automatic pause.
    pub(crate) fn input_blocked(&self) -> bool {
        self.preview.automatic
            || self.finishing
            || self.queued != 0
            || self.input.is_some()
            || self.sent_at.is_some()
    }

    pub(crate) fn shield_receipt(&self) -> Option<Arc<AtomicBool>> {
        self.shield.as_ref().map(|(_, ready)| ready.clone())
    }

    // A deadline only sets the earliest possible handoff. Even at or after
    // that deadline we must inspect the pool before authorizing input.
    fn watching_manual(&self) -> bool {
        self.manual_until.is_some()
            || self.manual_since.is_some()
            || (!self.preview.automatic && self.queued == 0)
    }

    fn drain_manual(&mut self, frame: Option<DesktopFrame>, now: Instant) -> bool {
        let changed = self.observe(frame, now);
        if let Some(deadline) = self.manual_until
            && now >= deadline
        {
            // Composited browsers can publish identical frames continuously.
            // A verified stationary frame drains the queue just like no frame.
            if !changed && self.manual_since.is_none() && self.aligned {
                self.manual_until = None;
            } else if now.duration_since(deadline) > Duration::from_secs(2) {
                self.pause("页面仍在变化 · 请等画面稳定后再试");
                return true;
            }
        }
        changed
    }

    /// No synthetic input for the open viewport. Coalesce a short repaint
    /// burst, but sample during sustained scrolling to preserve overlap.
    fn observe(&mut self, frame: Option<DesktopFrame>, now: Instant) -> bool {
        if let Some(frame) = frame
            && self.latest.as_ref().is_none_or(|f| f.rgba8 != frame.rgba8)
        {
            self.manual_since.get_or_insert(now);
            self.last_change = now;
            self.latest = Some(frame);
        }
        let Some(started) = self.manual_since else {
            return false;
        };
        let sample_ms = (u64::from(self.stitch.viewport_height()) / 9).clamp(48, 120);
        if now.duration_since(self.last_change) < Duration::from_millis(65)
            && now.duration_since(started) < Duration::from_millis(sample_ms)
        {
            return false;
        }
        self.manual_since = None;
        let Some(frame) = self.latest.take() else {
            return false;
        };
        let before = self.preview;
        let next = self.stitch.observe(&frame);
        match next {
            StitchResult::Unchanged => {
                if self.aligned {
                    return false;
                }
                self.aligned = true;
                self.preview.status = "已重新对齐 · 可继续滚动";
            }
            StitchResult::NoMatch => {
                if self.aligned {
                    self.accept(next);
                }
            }
            StitchResult::Added(_) => {
                self.preview.upward = self.stitch.upward() == Some(true);
                self.accept(next);
                if self.queued > 0 && self.queued_upward != self.preview.upward {
                    self.pause("请沿原方向滚动，以免重复拼接");
                }
                // Applying the fixed bars can keep the dimensions unchanged
                // even though the stitched contents have changed.
                return true;
            }
            StitchResult::Limit => {
                self.accept(next);
            }
        }
        before != self.preview
    }

    fn pause(&mut self, status: &'static str) {
        self.permit.store(false, Ordering::Release);
        self.permit = Arc::new(AtomicBool::new(true));
        self.preview.automatic = false;
        self.queued = 0;
        self.manual_until = None;
        self.preview.status = status;
        self.shield = None;
    }

    fn accept(&mut self, result: StitchResult) -> bool {
        match result {
            StitchResult::Added(_) => {
                self.aligned = true;
                self.preview.crop = self.stitch.crop(self.preview.auto_crop);
                self.preview.status = if self.preview.automatic {
                    "自动滚动中 · 空格暂停"
                } else {
                    "已拼接 · 继续滚动或按 Enter 完成"
                };
                true
            }
            StitchResult::Unchanged => {
                self.pause("画面未变化，可能已到边界 · Enter 完成");
                false
            }
            StitchResult::NoMatch => {
                self.aligned = false;
                self.pause("未能对齐 · 请回滚到上次位置，再缓慢滚动");
                false
            }
            StitchResult::Limit => {
                self.pause("已达到长图尺寸上限 · Enter 完成");
                self.stream = None;
                false
            }
        }
    }

    // Never upload the growing full-resolution texture on every wheel tick.
    fn thumbnail(&self) -> DesktopFrame {
        let src = self.stitch.image();
        let r = self.preview.crop;
        let scale = (r.width as f64 / 1200.)
            .max(r.height as f64 / 1800.)
            .max(1.);
        let w = ((r.width as f64 / scale).round() as u32).max(1);
        let h = ((r.height as f64 / scale).round() as u32).max(1);
        let mut bytes = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let row = (r.y as u32 + y * r.height / h) * src.width;
            for x in 0..w {
                let start = ((row + x * r.width / w) * 4) as usize;
                bytes.extend_from_slice(&src.rgba8[start..start + 4]);
            }
        }
        DesktopFrame::new(
            w,
            h,
            bytes,
            src.captured_at,
            src.topology_generation,
            FrameStatus::Ready,
        )
    }
}

impl CaptureRuntime {
    fn open_scroll(&mut self, crop: RectPx) -> Result<ScrollSession, &'static str> {
        let unavailable = "该窗口无法滚动截图，请重新框选或使用普通截图";
        if self.long_crop.is_some()
            || self.scrolling.is_some()
            || self.capture_intent != fb_ui::CaptureIntent::Screenshot
            || self
                .frozen_frame
                .as_ref()
                .is_none_or(|f| f.status != FrameStatus::Ready)
        {
            return Err(unavailable);
        }
        let RuntimeCaptureFrames::Windows(native) = &mut self.frames else {
            return Err(unavailable);
        };
        let (index, crop) = scroll_region(crop, self.windows.iter().map(|w| w.bounds))?;
        let window = self.windows[index];
        let source = native.frame_source_mut().map_err(|_| unavailable)?;
        let stream = source
            .scroll_window(window, self.display_id.ok_or(unavailable)?, crop)
            .map_err(|e| {
                if e == CaptureError::InvalidTarget {
                    "窗口位置或尺寸已变化，请重新取景"
                } else {
                    unavailable
                }
            })?;
        let started = Instant::now();
        let first = loop {
            if let Some(frame) = stream
                .read(source, self.clock.now(), self.topology.generation, None)
                .map_err(|_| unavailable)?
            {
                break frame;
            }
            if started.elapsed() > Duration::from_millis(800) {
                return Err(unavailable);
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let stitch = ScrollStitch::new(first).ok_or(unavailable)?;
        let mut session = ScrollSession::new(Some(stream), stitch);
        session.viewport = Some((crop, self.display_extent));
        Ok(session)
    }

    fn replace_frozen(&mut self, frame: DesktopFrame) {
        if let Some(receipt) = self.last_receipt.as_mut() {
            receipt.revision = receipt.revision.next();
            receipt.extent = PixelExtent::new(frame.width, frame.height);
        }
        self.frozen_frame = Some(frame);
    }

    fn finish_scroll(&mut self) {
        if let Some(session) = self.scrolling.take() {
            self.long_crop = Some(session.preview.crop);
            self.replace_frozen(session.stitch.into_image());
        }
    }

    pub(crate) fn scroll_action(&mut self, action: ScrollAction) -> String {
        if let ScrollAction::Start(crop) = action {
            match self.open_scroll(crop) {
                Ok(session) => {
                    self.scroll_error = None;
                    self.display_extent = (0, 0);
                    self.clear_windows();
                    self.replace_frozen(session.thumbnail());
                    self.scrolling = Some(session);
                    return "已进入长截图".into();
                }
                Err(message) => {
                    self.scroll_error = Some(message);
                    return message.into();
                }
            }
        }
        let Some(s) = self.scrolling.as_mut() else {
            return "长截图未启动".into();
        };
        if s.finishing {
            return "正在完成拼接".into();
        }
        if matches!(
            action,
            ScrollAction::Step { .. } | ScrollAction::SetAutomatic(true)
        ) {
            if !s.aligned || s.stream.is_none() {
                return s.preview.status.into();
            }
            if !s.preview.automatic && s.queued == 0 && s.sent_at.is_none() && s.input.is_none() {
                // An OS wheel can precede its WGC frame. Drain the manual
                // viewport before sending the first programmatic step.
                s.shield = Some((Instant::now(), Arc::new(AtomicBool::new(false))));
            }
        }
        match action {
            ScrollAction::Finish => {
                s.pause("正在完成拼接…");
                s.finishing = true;
                if s.sent_at.is_none() && s.input.is_none() {
                    if s.stream.is_some() {
                        s.finish_requested = Some(Instant::now());
                    } else {
                        self.finish_scroll();
                    }
                }
            }
            ScrollAction::ToggleCrop => {
                s.preview.auto_crop = !s.preview.auto_crop;
                s.preview.crop = s.stitch.crop(s.preview.auto_crop);
                self.frozen_frame = Some(s.thumbnail());
            }
            ScrollAction::Step { upward } if s.stream.is_some() => {
                if s.preview.automatic {
                    s.pause("已暂停自动滚动");
                } else if (s.queued > 0 && s.queued_upward != upward)
                    || (s.preview.upward != upward
                        && (s.sent_at.is_some() || s.input.is_some() || s.stitch.has_scroll()))
                {
                    s.pause("请沿原方向滚动，以免重复拼接");
                } else {
                    s.queued_upward = upward;
                    s.queued = (s.queued + 1).min(4);
                }
            }
            ScrollAction::SetAutomatic(false) => s.pause("已暂停 · 空格继续"),
            ScrollAction::SetAutomatic(true) if s.stream.is_some() => {
                s.preview.automatic = true;
                s.preview.status = "自动滚动中 · 空格暂停";
            }
            _ => {}
        }
        "已更新长截图".into()
    }

    pub(crate) fn tick_scroll(&mut self) -> bool {
        let Some(s) = self.scrolling.as_mut() else {
            return false;
        };
        let now = Instant::now();
        if let Some((requested, ready)) = &s.shield {
            if !ready.load(Ordering::Acquire) {
                if now.duration_since(*requested) < Duration::from_secs(2) {
                    return false;
                }
                s.pause("没有收到界面确认 · 已暂停滚动");
                return true;
            }
            s.shield = None;
            s.manual_until = Some(now + Duration::from_millis(120));
        }
        if now < s.read_after {
            return false;
        }
        if let Some(input) = &s.input {
            let reply = match input.result.try_recv() {
                Ok(reply) => reply,
                Err(mpsc::TryRecvError::Empty)
                    if input.issued.elapsed() < Duration::from_secs(2) =>
                {
                    return false;
                }
                Err(_) => None,
            };
            let current = Arc::ptr_eq(&s.permit, &input.permit);
            s.input = None;
            if reply.is_none() {
                // A cancelled provider from a prior run cannot pause a newer
                // run. Successful sends still need their last frame captured.
                if current {
                    s.pause("滚动已停止 · Enter 完成");
                }
                if s.finishing {
                    self.finish_scroll();
                    return true;
                }
                // Even a cancelled request may have held the native aperture
                // closed. Publish its release without altering a newer run.
                return true;
            }
            s.stamp = reply;
            s.sent_at = Some(now);
            s.last_change = now;
            s.refreshed = false;
            s.read_after = now + Duration::from_millis(50);
            return false;
        }
        if s.sent_at.is_none() && s.stream.is_some() && s.watching_manual() {
            let RuntimeCaptureFrames::Windows(native) = &mut self.frames else {
                return false;
            };
            s.read_after = now + Duration::from_millis(40);
            let frame = native
                .frame_source_mut()
                .map_err(|_| CaptureError::CaptureUnavailable)
                .and_then(|source| {
                    s.stream.as_ref().unwrap().read(
                        source,
                        self.clock.now(),
                        self.topology.generation,
                        None,
                    )
                });
            let changed = match frame {
                Ok(frame) => s.drain_manual(frame, now),
                Err(_) => {
                    s.stream = None;
                    s.latest = None;
                    s.manual_since = None;
                    s.pause("窗口已变化 · 已保留拼接结果 · Enter 完成");
                    true
                }
            };
            if s.finishing
                && (s.stream.is_none()
                    || s.finish_requested.is_some_and(|start| {
                        let elapsed = start.elapsed();
                        (elapsed >= Duration::from_millis(250) && s.manual_since.is_none())
                            || elapsed >= Duration::from_millis(900)
                    }))
            {
                self.finish_scroll();
                return true;
            }
            if changed {
                self.frozen_frame = Some(s.thumbnail());
            }
            if changed || s.watching_manual() {
                return changed;
            }
        }
        let Some(stream) = s.stream.as_mut() else {
            return false;
        };
        if s.sent_at.is_none() {
            if !s.aligned
                || (s.queued == 0 && !s.preview.automatic)
                || !s.permit.load(Ordering::Acquire)
            {
                return false;
            }
            if s.queued > 0 {
                s.preview.upward = s.queued_upward;
                s.queued -= 1;
            }
            s.input = Some(PendingInput {
                issued: now,
                permit: s.permit.clone(),
                result: stream.send_input(s.preview.upward, s.permit.clone()),
            });
            return false;
        }
        let RuntimeCaptureFrames::Windows(native) = &mut self.frames else {
            return false;
        };
        let result = native
            .frame_source_mut()
            .map_err(|_| CaptureError::CaptureUnavailable)
            .and_then(|source| {
                stream.read(source, self.clock.now(), self.topology.generation, s.stamp)
            });
        let elapsed = s.sent_at.unwrap().elapsed();
        match result {
            Err(_) => {
                s.pause("无法继续捕获此窗口 · Enter 完成");
                s.stream = None;
                s.latest = None;
            }
            Ok(frame) => {
                if let Some(frame) = frame
                    && s.latest.as_ref().is_none_or(|f| f.rgba8 != frame.rgba8)
                {
                    s.latest = Some(frame);
                    s.last_change = Instant::now();
                }
                let stable = s.last_change.elapsed() >= Duration::from_millis(160);
                if elapsed < Duration::from_millis(450)
                    || (s.latest.is_none()
                        && elapsed < Duration::from_millis(if s.refreshed { 1100 } else { 500 }))
                    || (!stable && elapsed < Duration::from_millis(1800))
                {
                    s.read_after = now + Duration::from_millis(40);
                    return false;
                }
                // A GDI application can leave a partial repaint in the pool.
                // Its overlap may be perfect while the newly exposed strip is
                // unfinished. Confirm the settled viewport before appending it.
                if stable && !s.refreshed {
                    s.refreshed = true;
                    if native
                        .frame_source_mut()
                        .is_ok_and(|source| stream.refresh(source).is_ok())
                    {
                        // This new pool was opened after the input. Static snapshots
                        // can have a pre-input timestamp (as for monitor_frame).
                        s.stamp = None;
                        s.latest = None;
                        s.read_after = now + Duration::from_millis(32);
                        return false;
                    }
                }
                if !stable {
                    s.latest = None;
                    s.aligned = false;
                    s.pause("画面持续变化，已保留上次结果 · Enter 完成");
                } else if let Some(frame) = s.latest.take() {
                    let result = s.stitch.append(&frame, s.preview.upward);
                    if s.accept(result) {
                        self.frozen_frame = Some(s.thumbnail());
                    }
                } else {
                    s.pause("画面未变化，可能已到边界 · Enter 完成");
                }
            }
        }
        s.sent_at = None;
        s.read_after = Instant::now() + Duration::from_millis(80);
        if s.finishing {
            self.finish_scroll();
        }
        true
    }
}

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::thread;
use std::time::Duration;

use crate::capture::RuntimeClock;
use crate::desktop::wake_runtime;
use fb_core::{MonoTime, MonotonicClock};
use fb_image::{FrozenMetricsSnapshot as Frozen, MetricKind as ImageMetric, MetricUnit as Unit};
use fb_metrics::{DeviceIdentity as Device, DeviceKind as Kind, MetricKind as M, MetricsSnapshot};
use fb_ui::{MonitorAction, MonitorView};

const GROUPS: [Kind; 5] = [
    Kind::Cpu,
    Kind::Memory,
    Kind::Gpu,
    Kind::Disk,
    Kind::Network,
];
const PRIMARY: [M; 5] = [
    M::CpuTotal,
    M::MemoryFraction,
    M::GpuUtilization,
    M::DiskActivityFraction,
    M::NetworkReceiveBytesPerSecond,
];
const METRICS: [(usize, M, ImageMetric); 8] = [
    (0, M::CpuTotal, ImageMetric::CpuTotal),
    (1, M::MemoryFraction, ImageMetric::MemoryFraction),
    (2, M::GpuUtilization, ImageMetric::GpuUtilization),
    (
        3,
        M::DiskActivityFraction,
        ImageMetric::DiskActivityFraction,
    ),
    (
        3,
        M::DiskReadBytesPerSecond,
        ImageMetric::DiskReadBytesPerSecond,
    ),
    (
        3,
        M::DiskWriteBytesPerSecond,
        ImageMetric::DiskWriteBytesPerSecond,
    ),
    (
        4,
        M::NetworkReceiveBytesPerSecond,
        ImageMetric::NetworkReceiveBytesPerSecond,
    ),
    (
        4,
        M::NetworkTransmitBytesPerSecond,
        ImageMetric::NetworkTransmitBytesPerSecond,
    ),
];
pub fn group(metric: ImageMetric) -> Option<usize> {
    METRICS.iter().find(|(_, _, m)| *m == metric).map(|x| x.0)
}
type Picks = [Option<Device>; 5];
const ALL_DISKS: u64 = u64::MAX;
fn format_rate(bytes: f64) -> String {
    let mut value = bytes;
    let mut unit = "B/s";
    for next in ["KB/s", "MB/s", "GB/s"] {
        if value < 999.5 {
            break;
        }
        value /= 1000.;
        unit = next;
    }
    if bytes > 0. && bytes < 0.5 {
        return "<1 B/s".into();
    }
    let digits = if unit == "B/s" || value >= 100. {
        0
    } else if value >= 10. {
        1
    } else {
        2
    };
    format!("{value:.digits$} {unit}")
}

#[cfg(any(windows, test))]
fn disk_total(disks: &std::collections::BTreeMap<u64, [Option<f64>; 3]>) -> [Option<f64>; 3] {
    std::array::from_fn(|lane| {
        disks.values().try_fold(0_f64, |acc, disk| {
            let value = disk[lane]?;
            Some(if lane == 2 {
                acc.max(value)
            } else {
                acc + value
            })
        })
    })
}

struct Data {
    interfaces: std::collections::BTreeMap<u64, (String, bool)>,
    logical: Vec<((u16, u16), f64)>,
    free_gib: std::collections::BTreeMap<u64, Vec<(char, f64)>>,
    snapshot: MetricsSnapshot,
    devices: Vec<Device>,
}
impl Data {
    fn choices(&self, i: usize) -> Vec<Device> {
        self.devices
            .iter()
            .copied()
            .filter(|d| d.kind == GROUPS[i])
            .collect()
    }
    fn device(&self, i: usize, picks: &Picks) -> Option<Device> {
        let choices = self.choices(i);
        match picks[i] {
            Some(chosen) => choices.contains(&chosen).then_some(chosen),
            None if i == 4 => {
                // Compare recent throughput within each interface, never sum a
                // tunnel with its carrier. Prefer a busy hardware adapter.
                choices.into_iter().max_by_key(|d| {
                    let mut valid = false;
                    let mut traffic = 0.;
                    for metric in [
                        M::NetworkReceiveBytesPerSecond,
                        M::NetworkTransmitBytesPerSecond,
                    ] {
                        let points = self.snapshot.points(*d, metric);
                        valid |= points.last().is_some_and(|p| p.value().is_some());
                        traffic += points
                            .iter()
                            .rev()
                            .take(5)
                            .filter_map(|p| p.value())
                            .sum::<f64>();
                    }
                    let physical = self.interfaces.get(&d.id).is_some_and(|x| x.1);
                    (valid, traffic > 0., physical, traffic as u64)
                })
            }
            None => choices.first().copied(),
        }
    }
    fn view(&self, picks: &Picks, page: usize, now: MonoTime) -> MonitorView {
        let mut view = MonitorView::default();
        for (i, metric) in PRIMARY.iter().enumerate() {
            let list = self.choices(i);
            view.devices[i] = list.iter().map(|d| d.generation.value()).collect();
            if i == 3 {
                view.device_names[i] = list
                    .iter()
                    .map(|d| {
                        if d.id == ALL_DISKS {
                            return "全部磁盘".into();
                        }
                        let mut title = format!("磁盘 {}", d.id);
                        if let Some(volumes) = self.free_gib.get(&d.id) {
                            for (letter, _) in volumes.iter().take(3) {
                                title.push_str(&format!(" {letter}:"));
                            }
                        }
                        title
                    })
                    .collect();
            }
            if i == 4 {
                view.device_names[i] = list
                    .iter()
                    .map(|d| {
                        let name = self.interfaces.get(&d.id).map_or("网络", |x| x.0.as_str());
                        if name.chars().count() > 12 {
                            format!("{}…", name.chars().take(11).collect::<String>())
                        } else {
                            name.to_owned()
                        }
                    })
                    .collect();
                // Generation zero is reserved for restoring automatic selection.
                view.devices[i].insert(0, 0);
                view.device_names[i].insert(0, "自动".into());
            }
            view.values[i] = "不可用".into();
            let Some(d) = self.device(i, picks) else {
                continue;
            };
            view.selected[i] = list.iter().position(|x| *x == d);
            view.all_disks |= i == 3 && d.id == ALL_DISKS;
            if i == 4 {
                let index = view.selected[i].unwrap() + 1;
                let name = &view.device_names[i][index];
                view.device_names[i][0] =
                    format!("自动 · {}", name.chars().take(8).collect::<String>());
                view.selected[i] = Some(if picks[i].is_none() { 0 } else { index });
            }
            let last = |m| {
                self.snapshot
                    .points(d, m)
                    .last()
                    .filter(|p| now.saturating_duration_since(p.at()) <= 2_000)
                    .and_then(|p| p.value())
            };
            let rate = |m| last(m).map_or("不可用".into(), format_rate);
            let gb = |m| last(m).map_or("不可用".into(), |v| format!("{:.1} GB", v / 1e9));
            let history = |kind| {
                self.snapshot
                    .points(d, kind)
                    .iter()
                    .filter_map(|point| {
                        let age = now.saturating_duration_since(point.at());
                        (age < 60_000 && point.at() <= now)
                            .then(|| (age as u32, point.value().map(|v| v as f32)))
                    })
                    .collect::<Vec<_>>()
            };
            if i >= 3 {
                let [first, second] = if i == 3 {
                    [M::DiskReadBytesPerSecond, M::DiskWriteBytesPerSecond]
                } else {
                    [
                        M::NetworkReceiveBytesPerSecond,
                        M::NetworkTransmitBytesPerSecond,
                    ]
                };
                view.trends[i] = history(first);
                view.secondary[i] = history(second);
                view.rates[i - 3] = [rate(first), rate(second)];
            } else {
                view.trends[i] = history(*metric);
            }
            if let Some(value) = last(*metric) {
                if i == 4 {
                    view.values[i] = format_rate(value).replace(' ', "");
                } else {
                    view.values[i] = format!("{:.0}%", value * 100.);
                    view.detail_values[i] = format!("{:.1}%", value * 100.);
                }
            }
            match i {
                0 if !self.logical.is_empty() => {
                    let pages = self.logical.len().div_ceil(3);
                    let position = page % pages;
                    view.extra[i] = format!("逻辑处理器  {}/{}", position + 1, pages);
                    view.details[i] = self
                        .logical
                        .chunks(3)
                        .nth(position)
                        .unwrap()
                        .iter()
                        .map(|((g, k), v)| format!("{g}.{k}  {:.0}%", v * 100.))
                        .collect::<Vec<_>>()
                        .join("    ");
                }
                1 => {
                    view.memory_fraction = last(*metric).map(|v| v as f32);
                    view.details[i] = match (last(M::MemoryUsed), last(M::MemoryTotal)) {
                        (Some(used), Some(total)) => {
                            format!("{:.1} / {:.1} GB", used / 1e9, total / 1e9)
                        }
                        _ => "不可用".into(),
                    };
                    view.extra[i] = gb(M::MemoryAvailable);
                }
                2 => {
                    view.details[i] = match (last(M::GpuDedicatedUsed), last(M::GpuDedicatedTotal))
                    {
                        (Some(used), Some(total)) => {
                            format!("{:.1} / {:.1} GB", used / 1e9, total / 1e9)
                        }
                        _ => gb(M::GpuDedicatedUsed),
                    };
                    view.shared_gpu_memory = gb(M::GpuSharedUsed);
                    view.extra[i] = last(M::GpuTemperature)
                        .map_or("不可用".into(), |v| format!("{v:.0} °C"));
                }
                3 => {
                    view.details[i] = view.values[i].clone();
                    if let Some(volumes) = self.free_gib.get(&d.id) {
                        view.extra[i] = volumes
                            .iter()
                            .map(|(letter, size)| {
                                format!("{letter} 盘可用  {:.1} GB", size * 1_073_741_824. / 1e9)
                            })
                            .collect::<Vec<_>>()
                            .join("    ");
                    }
                }
                4 => {
                    let peak = |line: &[(u32, Option<f32>)]| {
                        line.iter()
                            .filter_map(|(_, v)| *v)
                            .reduce(f32::max)
                            .map_or("暂无数据".into(), |v| format_rate(v as f64))
                    };
                    view.details[i] = peak(&view.trends[i]);
                    view.extra[i] = peak(&view.secondary[i]);
                }
                _ => {}
            }
        }
        view
    }
    fn freeze(&self, at: MonoTime, picks: &Picks) -> Frozen {
        let series = METRICS
            .into_iter()
            .filter_map(|(i, metric, out)| {
                let d = self.device(i, picks)?;
                let ordinal = self.choices(i).iter().position(|x| *x == d)? as u64;
                let points: Vec<_> = self
                    .snapshot
                    .points(d, metric)
                    .iter()
                    .filter(|p| p.at() <= at && at.saturating_duration_since(p.at()) < 60_000)
                    .map(|p| {
                        fb_image::MetricPoint::new(
                            p.at(),
                            p.value(),
                            match p.unit() {
                                fb_metrics::MetricUnit::Fraction => Unit::Fraction,
                                fb_metrics::MetricUnit::BytesPerSecond => Unit::BytesPerSecond,
                                fb_metrics::MetricUnit::Bytes => Unit::Bytes,
                                fb_metrics::MetricUnit::Celsius => Unit::Celsius,
                            },
                        )
                    })
                    .collect();
                let kind = [
                    fb_image::DeviceKind::Cpu,
                    fb_image::DeviceKind::Memory,
                    fb_image::DeviceKind::Gpu,
                    fb_image::DeviceKind::Disk,
                    fb_image::DeviceKind::Network,
                ][i];
                points.iter().any(|p| p.value().is_some()).then(|| {
                    fb_image::MetricSeriesSnapshot::new(
                        fb_image::DeviceIdentity::new(kind, ordinal, d.generation),
                        out,
                        points,
                    )
                })
            })
            .collect();
        Frozen::new(at, series)
    }
}

pub struct Trigger {
    at: MonoTime,
    local: String,
    data: Option<Arc<Data>>,
    picks: Picks,
}
impl Trigger {
    pub fn resolve(self) -> Frozen {
        self.data
            .map_or_else(
                || Frozen::new(self.at, Vec::new()),
                |data| data.freeze(self.at, &self.picks),
            )
            .with_local_time(self.local)
    }
}
pub struct Monitor {
    cpu_page: usize,
    clock: RuntimeClock,
    latest: Arc<Mutex<Option<Arc<Data>>>>,
    dirty: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    picks: Picks,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}
impl Monitor {
    pub fn start(
        clock: RuntimeClock,
        wake: Arc<Mutex<Option<fb_ui::DesktopWake>>>,
        epoch: Arc<AtomicU64>,
    ) -> Self {
        #[cfg(not(windows))]
        let _ = (wake, epoch);
        let this = Self {
            cpu_page: 0,
            clock: clock.clone(),
            latest: Default::default(),
            dirty: Default::default(),
            stop: Default::default(),
            paused: Default::default(),
            picks: [None; 5],
        };
        #[cfg(windows)]
        if !cfg!(test) {
            let (latest, dirty, stop, paused) = (
                this.latest.clone(),
                this.dirty.clone(),
                this.stop.clone(),
                this.paused.clone(),
            );
            let _ = thread::Builder::new()
                .name("floatbean-metrics".into())
                .spawn(move || {
                    let mut sampler: Option<Sampler> = None;
                    let mut generation = 0;
                    while !stop.load(Ordering::Acquire) {
                        let start = std::time::Instant::now();
                        let current = epoch.load(Ordering::Acquire);
                        if current != generation {
                            sampler = None;
                            generation = current;
                        }
                        if !fb_win::interactive_session() {
                            sampler = None;
                            *latest.lock().unwrap() = None;
                        } else if paused.load(Ordering::Acquire) {
                            if let Some(worker) = sampler.as_mut() {
                                worker.collector.pause();
                            }
                        } else {
                            let worker = sampler.get_or_insert_with(|| Sampler::new(clock.clone()));
                            if worker.collector.is_paused() {
                                worker.collector.resume();
                            }
                            let data = worker.read();
                            let mut slot = latest.lock().unwrap();
                            if current == epoch.load(Ordering::Acquire)
                                && !paused.load(Ordering::Acquire)
                            {
                                *slot = Some(Arc::new(data));
                            }
                        }
                        if !dirty.swap(true, Ordering::AcqRel) {
                            wake_runtime(&wake);
                        }
                        thread::sleep(Duration::from_secs(1).saturating_sub(start.elapsed()));
                    }
                });
        }
        this
    }
    pub fn clear(&mut self) {
        *self.latest.lock().unwrap() = None;
        self.dirty.store(true, Ordering::Release);
    }
    pub fn action(&mut self, action: MonitorAction) {
        match action {
            MonitorAction::Pause => {
                self.paused.fetch_xor(true, Ordering::AcqRel);
            }
            MonitorAction::Cycle(0) => self.cpu_page = self.cpu_page.wrapping_add(1),
            MonitorAction::SelectDevice(4, 0) => self.picks[4] = None,
            MonitorAction::SelectDevice(i, generation) if i < 5 => {
                if let Some(data) = self.latest.lock().unwrap().as_ref()
                    && let Some(device) = data
                        .choices(i)
                        .into_iter()
                        .find(|d| d.generation.value() == generation)
                {
                    self.picks[i] = Some(device);
                }
            }
            MonitorAction::Cycle(i) if i < 5 => {
                if let Some(data) = self.latest.lock().unwrap().as_ref() {
                    let choices = data.choices(i);
                    if let Some(d) = data.device(i, &self.picks) {
                        let index = choices.iter().position(|x| *x == d).unwrap_or(0);
                        self.picks[i] = Some(choices[(index + 1) % choices.len()]);
                    }
                }
            }
            _ => {}
        }
        self.dirty.store(true, Ordering::Release);
    }
    pub fn take(&self) -> Option<MonitorView> {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return None;
        }
        let latest = self.latest.lock().unwrap().clone();
        let mut view = latest.map_or_else(
            || MonitorView {
                paused: self.paused.load(Ordering::Acquire),
                ..Default::default()
            },
            |data| data.view(&self.picks, self.cpu_page, self.clock.now()),
        );
        view.paused = self.paused.load(Ordering::Acquire);
        Some(view)
    }
    pub fn freeze(&self) -> Trigger {
        let (at, data) = {
            let slot = self.latest.lock().unwrap();
            (self.clock.now(), slot.clone())
        };
        #[cfg(windows)]
        let local = fb_win::metrics::local_time();
        #[cfg(not(windows))]
        let local = format!("{}ms", at.as_millis());
        Trigger {
            at,
            local,
            data,
            picks: self.picks,
        }
    }
}

#[cfg(windows)]
struct Sampler {
    reader: fb_win::metrics::Sources,
    collector: fb_metrics::MetricsCollector<RuntimeClock>,
    active: Vec<Device>,
    next: u64,
}
#[cfg(windows)]
impl Sampler {
    fn new(clock: RuntimeClock) -> Self {
        Self {
            reader: fb_win::metrics::Sources::default(),
            collector: fb_metrics::MetricsCollector::new(clock),
            active: Vec::new(),
            next: 1,
        }
    }
    fn read(&mut self) -> Data {
        let raw = self.reader.sample();
        let mut devices = Vec::new();
        let mut identify = |kind, id| {
            let d = self
                .active
                .iter()
                .copied()
                .find(|d| d.kind == kind && d.id == id)
                .unwrap_or_else(|| {
                    let d = Device::new(kind, id, fb_core::DeviceGeneration::new(self.next));
                    self.next += 1;
                    d
                });
            devices.push(d);
            d
        };
        let c = &mut self.collector;
        if let Some(v) = raw.cpu {
            c.sample_cpu(identify(Kind::Cpu, 0), v);
        }
        if let Some(v) = raw.memory {
            c.sample_memory(identify(Kind::Memory, 0), v);
        }
        let cards: std::collections::BTreeSet<_> = raw
            .gpu
            .keys()
            .chain(raw.dedicated.keys())
            .chain(raw.shared.keys())
            .copied()
            .collect();
        for id in cards {
            let d = identify(Kind::Gpu, id);
            for (metric, values) in [
                (M::GpuUtilization, &raw.gpu),
                (M::GpuDedicatedUsed, &raw.dedicated),
                (M::GpuSharedUsed, &raw.shared),
            ] {
                c.sample_formatted(d, metric, values.get(&id).copied());
            }
        }
        let mut free_gib = raw.free_gib;
        let total = (!raw.disks.is_empty()).then(|| (ALL_DISKS, disk_total(&raw.disks)));
        if total.is_some() {
            let volumes = free_gib.values().flatten().copied().collect();
            free_gib.insert(ALL_DISKS, volumes);
        }
        for (id, values) in total.into_iter().chain(raw.disks) {
            let d = identify(Kind::Disk, id);
            for (metric, v) in [
                M::DiskReadBytesPerSecond,
                M::DiskWriteBytesPerSecond,
                M::DiskActivityFraction,
            ]
            .into_iter()
            .zip(values)
            {
                c.sample_formatted(d, metric, v);
            }
        }
        for (id, v) in raw.network {
            c.sample_network(identify(Kind::Network, id), v);
        }
        for d in &self.active {
            if !devices.contains(d) {
                c.remove_device(*d);
            }
        }
        self.active = devices.clone();
        Data {
            logical: raw.logical.into_iter().collect(),
            interfaces: raw.interfaces,
            free_gib,
            snapshot: c.snapshot(),
            devices,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::RuntimeCaptureFrames;
    use crate::editor::{build_editor_snapshot, handle_editor_command};
    use crate::{CaptureRuntime, EditorCommand, startup};
    use fb_core::Revision;
    #[test]
    fn rates_and_disk_totals_preserve_small_values_and_gaps() {
        assert_eq!(format_rate(0.), "0 B/s");
        assert_eq!(format_rate(42.), "42 B/s");
        assert_eq!(format_rate(46_000.), "46.0 KB/s");
        assert_eq!(format_rate(2.35e6), "2.35 MB/s");
        assert_eq!(format_rate(1.5e9), "1.50 GB/s");
        let disks = [
            (0, [Some(12.), None, Some(0.2)]),
            (1, [Some(3.), Some(6.), Some(0.9)]),
        ]
        .into();
        assert_eq!(disk_total(&disks), [Some(15.), None, Some(0.9)]);
    }

    #[test]
    fn auto_network_prefers_busy_hardware_and_manual_choice_is_independent() {
        let clock = fb_core::TestClock::new(100);
        let mut c = fb_metrics::MetricsCollector::new(clock.clone());
        let devices: Vec<_> = (1..=3)
            .map(|id| Device::network(id, fb_core::DeviceGeneration::new(id)))
            .collect();
        for &d in &devices {
            c.sample_network(d, fb_core::NetworkCounterSnapshot::new(0, 0));
        }
        clock.set(2100);
        for (&d, bytes) in devices.iter().zip([0, 8000, 9000]) {
            c.sample_network(d, fb_core::NetworkCounterSnapshot::new(bytes, 0));
        }
        let mut data = Data {
            logical: vec![],
            free_gib: Default::default(),
            snapshot: c.snapshot(),
            devices,
            interfaces: [
                (1, ("idle".into(), true)),
                (2, ("eth".into(), true)),
                (3, ("tun".into(), false)),
            ]
            .into(),
        };
        let mut picks = [None; 5];
        let now = MonoTime::from_millis(2100);
        let view = data.view(&picks, 0, now);
        assert_eq!(view.rates[1][0], "4.00 KB/s");
        assert_eq!(view.device_names[4][0], "自动 · eth");
        picks[4] = Some(data.devices[2]);
        assert_eq!(data.view(&picks, 0, now).rates[1][0], "4.50 KB/s");
        data.devices.remove(1);
        assert_eq!(data.device(4, &[None; 5]), picks[4]);
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "live Windows I/O probe"]
    fn trace_live_throughput() {
        let clock = RuntimeClock::default();
        let mut sampler = Sampler::new(clock.clone());
        let start = std::time::Instant::now();
        for second in 0..22 {
            let data = sampler.read();
            let now = clock.now();
            let view = data.view(&[None; 5], 0, now);
            let mut disks = Vec::new();
            for d in data.choices(3) {
                let mut picks = [None; 5];
                picks[3] = Some(d);
                let single = data.view(&picks, 0, now);
                disks.push((d.id, single.rates[0].clone()));
            }
            println!(
                "t={second} {:?} {:?} {:?}",
                view.device_names[4].first(),
                view.rates[1],
                disks
            );
            thread::sleep(Duration::from_secs(second + 1).saturating_sub(start.elapsed()));
        }
    }

    #[test]
    fn live_plot_keeps_real_time_spacing_both_lanes_and_never_reuses_a_disk_number() {
        let clock = fb_core::TestClock::new(1_000);
        let mut c = fb_metrics::MetricsCollector::new(clock.clone());
        let disk = Device::new(Kind::Disk, 3, fb_core::DeviceGeneration::new(8));
        let replacement = Device::new(Kind::Disk, 3, fb_core::DeviceGeneration::new(9));
        c.sample_formatted(disk, M::DiskReadBytesPerSecond, Some(2e6));
        clock.set(5_100);
        c.sample_formatted(disk, M::DiskReadBytesPerSecond, Some(12e6));
        c.sample_formatted(disk, M::DiskWriteBytesPerSecond, Some(3e6));
        c.sample_formatted(disk, M::DiskActivityFraction, Some(0.75));
        let mut data = Data {
            interfaces: Default::default(),
            logical: vec![],
            free_gib: [(3, vec![('C', 1.0), ('D', 3.0)])].into(),
            snapshot: c.snapshot(),
            devices: vec![disk],
        };
        let mut picks = [None; 5];
        picks[3] = Some(disk);
        let view = data.view(&picks, 0, MonoTime::from_millis(5_200));
        assert_eq!(view.values[3], "75%");
        assert_eq!(view.rates[0], ["12.0 MB/s", "3.00 MB/s"]);
        assert_eq!(view.trends[3].first(), Some(&(4200, Some(2e6))));
        assert_eq!(view.trends[3].last(), Some(&(100, Some(12e6))));
        assert_eq!(view.secondary[3].last(), Some(&(100, Some(3e6))));
        assert!(view.extra[3].contains("C 盘可用") && view.extra[3].contains("D 盘可用"));
        let expired = data.view(&picks, 0, MonoTime::from_millis(65_100));
        assert!(expired.trends[3].is_empty() && expired.secondary[3].is_empty());
        assert_eq!(expired.values[3], "不可用");
        data.devices = vec![replacement];
        let removed = data.view(&picks, 0, MonoTime::from_millis(5_200));
        assert_eq!(removed.values[3], "不可用");
        assert!(removed.trends[3].is_empty());
        assert_eq!(removed.devices[3], [9]);
        assert!(removed.selected[3].is_none());
    }

    #[test]
    fn only_the_selected_gpu_contributes_samples_and_a_missing_temperature_is_explicit() {
        let mut c = fb_metrics::MetricsCollector::new(fb_core::TestClock::new(100));
        let gpu = |n| Device::new(Kind::Gpu, n, fb_core::DeviceGeneration::new(n + 22));
        for (n, load) in [(0, 0.64), (1, 0.08)] {
            c.sample_formatted(gpu(n), M::GpuUtilization, Some(load));
        }
        c.sample_formatted(gpu(1), M::GpuDedicatedUsed, Some(3.1e9));
        c.sample_formatted(gpu(1), M::GpuSharedUsed, Some(0.8e9));
        let data = Data {
            interfaces: Default::default(),
            logical: vec![],
            free_gib: Default::default(),
            snapshot: c.snapshot(),
            devices: vec![gpu(0), gpu(1)],
        };
        let mut picks = [None; 5];
        picks[2] = Some(gpu(1));
        let view = data.view(&picks, 0, MonoTime::from_millis(100));
        assert_eq!(view.values[2], "8%");
        assert_eq!(view.devices[2], [22, 23]);
        assert_eq!(view.trends[2], vec![(0, Some(0.08))]);
        assert_eq!(view.details[2], "3.1 GB");
        assert_eq!(view.shared_gpu_memory, "0.8 GB");
        assert_eq!(view.extra[2], "不可用");
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "controlled Windows sampler soak, no desktop capture"]
    fn sampler_soak() {
        use std::io::Write;
        let mut log =
            std::fs::File::create_new(std::env::var_os("FB_SAMPLER_CSV").unwrap()).unwrap();
        writeln!(log, "second,elapsed_ms,read_us,groups,cycle_ms").unwrap();
        let clock = RuntimeClock::default();
        let mut sampler = Sampler::new(clock.clone());
        let mut runtime = CaptureRuntime::default();
        assert!(matches!(runtime.frames, RuntimeCaptureFrames::Memory(_)));
        let start = std::time::Instant::now();
        let mut cycles = 0;
        let mut missing = 0;
        for second in 0..28800 {
            let tick = start.elapsed();
            assert!(tick.as_secs() < second + 2, "missed sampler deadline");
            let data = sampler.read();
            let read_us = (start.elapsed() - tick).as_micros();
            let mut groups = 0;
            let mut cycle_ms = 0;
            if second % 120 == 30 {
                let now = clock.now();
                let frozen = data.freeze(now, &[None; 5]);
                let view = data.view(&[None; 5], 0, now);
                groups = (0..5)
                    .filter(|&i| {
                        !view.trends[i].is_empty()
                            && frozen.series().iter().any(|s| group(s.metric()) == Some(i))
                    })
                    .count();
                missing += usize::from(groups != 5);
                runtime.performance = Some(frozen);
                let before = start.elapsed();
                runtime.capture(Revision::new(second)).unwrap();
                assert!(runtime.editor().is_some());
                runtime.cancel_editor();
                assert!(
                    !runtime.capture_active()
                        && runtime.editor().is_none()
                        && runtime.performance.is_none()
                );
                cycle_ms = (start.elapsed() - before).as_millis();
                cycles += 1;
            }
            writeln!(
                log,
                "{second},{},{read_us},{groups},{cycle_ms}",
                tick.as_millis()
            )
            .unwrap();
            thread::sleep(Duration::from_secs(second + 1).saturating_sub(start.elapsed()));
        }
        println!(
            "elapsed_ms={} cycles={cycles} incomplete_groups={missing}",
            start.elapsed().as_millis()
        );
        assert_eq!(cycles, 240);
        assert_eq!(missing, 0);
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "real Windows counters"]
    fn live_counters_reach_the_island_and_the_same_frozen_export() {
        let clock = RuntimeClock::default();
        let mut sampler = Sampler::new(clock.clone());
        sampler.read();
        std::thread::sleep(Duration::from_secs(1));
        let data = sampler.read();
        assert!(!data.logical.is_empty());
        let view = data.view(&[None; 5], 0, clock.now());
        let frozen = data.freeze(clock.now(), &[None; 5]);
        for i in 0..5 {
            assert!(
                frozen.series().iter().any(|s| group(s.metric()) == Some(i)),
                "group {i}"
            );
            assert!(!view.trends[i].is_empty());
        }
    }
    #[test]
    #[cfg(windows)]
    #[ignore = "90 seconds of local Windows counters, no desktop input"]
    fn live_pause_keeps_a_bounded_window_and_immutable_capture() {
        let clock = RuntimeClock::default();
        let mut sampler = Sampler::new(clock.clone());
        let start = std::time::Instant::now();
        let mut captured = None;
        let mut paused = false;
        let mut resumed = false;
        loop {
            let elapsed = start.elapsed().as_secs();
            if !paused && elapsed >= 45 {
                sampler.collector.pause();
                paused = true;
                thread::sleep(Duration::from_secs(8));
                sampler.collector.resume();
                resumed = true;
            }
            let data = sampler.read();
            let at = clock.now();
            if elapsed >= 18 && captured.is_none() {
                let frozen = data.freeze(at, &[None; 5]);
                assert!(!frozen.series().is_empty());
                captured = Some((at, frozen));
            }
            if elapsed >= 90 {
                assert!(resumed);
                let view = data.view(&[None; 5], 0, at);
                for (index, line) in view.trends.iter().enumerate() {
                    let gap = line
                        .windows(2)
                        .any(|w| w[0].0.saturating_sub(w[1].0) >= 8_000);
                    println!("group {index}: {} points, pause gap {gap}", line.len());
                    assert!(gap && line.iter().all(|(age, _)| *age < 60_000));
                }
                let (trigger, frozen) = captured.unwrap();
                assert!(
                    frozen
                        .series()
                        .iter()
                        .all(|s| s.points().iter().all(|p| p.at() <= trigger))
                );
                assert!(
                    data.freeze(MonoTime::from_millis(at.as_millis() + 60_001), &[None; 5])
                        .series()
                        .is_empty()
                );
                break;
            }
            let interval = if elapsed < 60 { 1000 } else { 1500 };
            thread::sleep(Duration::from_millis(interval));
        }
    }

    #[test]
    fn chart_roundtrip_has_no_effect_after_deselection() {
        let mut runtime = startup();
        let clock = fb_core::TestClock::new(100);
        let mut collector = fb_metrics::MetricsCollector::new(clock);
        let device = Device::memory(98765, fb_core::DeviceGeneration::new(8));
        collector.sample_memory(device, fb_core::MemoryCounterSnapshot::new(100, 60));
        let data = Data {
            interfaces: Default::default(),
            logical: vec![],
            free_gib: Default::default(),
            snapshot: collector.snapshot(),
            devices: vec![device],
        };
        let frozen = data.freeze(MonoTime::from_millis(101), &[None; 5]);
        assert_ne!(frozen.series()[0].device().id, 98765);
        runtime.capture.performance = Some(frozen);
        runtime.capture.capture(Revision::new(5)).unwrap();
        let plain = runtime.capture.submit_png(Revision::new(5)).unwrap();
        assert_eq!(
            build_editor_snapshot(&runtime).chart_available,
            [false, true, false, false, false]
        );
        handle_editor_command(&mut runtime, EditorCommand::TogglePerformance);
        let preview = runtime.capture.last_composite().unwrap();
        assert_eq!(preview.attached_metrics(), &[ImageMetric::MemoryFraction]);
        let version = preview.revision();
        assert_ne!(runtime.capture.submit_png(version).unwrap(), plain);
        handle_editor_command(&mut runtime, EditorCommand::ToggleChart(1));
        let version = runtime.capture.current_revision().unwrap();
        assert_eq!(runtime.capture.submit_png(version).unwrap(), plain);
    }
    #[test]
    fn frozen_export_uses_only_selected_devices_and_trigger_window() {
        let clock = fb_core::TestClock::new(100);
        let mut c = fb_metrics::MetricsCollector::new(clock.clone());
        let d = fb_metrics::DeviceIdentity::memory(1, fb_core::DeviceGeneration::new(1));
        c.sample_memory(d, fb_core::MemoryCounterSnapshot::new(100, 60));
        clock.set(200);
        c.sample_memory(d, fb_core::MemoryCounterSnapshot::new(100, 1));
        let data = Data {
            interfaces: Default::default(),
            logical: vec![],
            free_gib: Default::default(),
            snapshot: c.snapshot(),
            devices: vec![d],
        };
        let frozen = data.freeze(MonoTime::from_millis(150), &[None; 5]);
        assert_eq!(frozen.series().len(), 1);
        assert_eq!(frozen.series()[0].points()[0].value(), Some(0.4));
        assert_eq!(frozen.series()[0].points().len(), 1);
        assert!(
            data.freeze(MonoTime::from_millis(60_200), &[None; 5])
                .series()
                .is_empty()
        );
    }
}

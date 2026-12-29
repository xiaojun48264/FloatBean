//! Windows counter handles are opened, sampled and dropped on the same thread.
use fb_core::{CpuCounterSnapshot, MemoryCounterSnapshot, NetworkCounterSnapshot};
use std::collections::BTreeMap;
use windows::{
    Win32::{
        Foundation::FILETIME,
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
        System::{
            Performance::*,
            SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
        },
    },
    core::{PCWSTR, w},
};

pub fn local_time() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

#[derive(Default)]
pub struct Counters {
    pub cpu: Option<CpuCounterSnapshot>,
    pub logical: BTreeMap<(u16, u16), f64>,
    pub free_gib: BTreeMap<u64, Vec<(char, f64)>>,
    pub memory: Option<MemoryCounterSnapshot>,
    pub interfaces: BTreeMap<u64, (String, bool)>,
    pub network: BTreeMap<u64, NetworkCounterSnapshot>,
    pub gpu: BTreeMap<u64, f64>,
    pub dedicated: BTreeMap<u64, f64>,
    pub shared: BTreeMap<u64, f64>,
    pub disks: BTreeMap<u64, [Option<f64>; 3]>,
}

fn cpu() -> Option<CpuCounterSnapshot> {
    let mut times = [FILETIME::default(); 3];
    unsafe {
        GetSystemTimes(
            Some(&mut times[0]),
            Some(&mut times[1]),
            Some(&mut times[2]),
        )
        .ok()?
    }
    let [idle, kernel, user] =
        times.map(|t| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime));
    Some(CpuCounterSnapshot::new(
        kernel.checked_add(user)?,
        idle,
        Vec::new(),
    ))
}
fn memory() -> Option<MemoryCounterSnapshot> {
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut m).ok()? }
    Some(MemoryCounterSnapshot::new(m.ullTotalPhys, m.ullAvailPhys))
}
fn network() -> Counters {
    let mut table = std::ptr::null_mut();
    let mut counters = Counters::default();
    unsafe {
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return counters;
        }
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        for row in rows {
            if row.Type != MIB_IF_TYPE_LOOPBACK && row.OperStatus == IfOperStatusUp {
                let end = row
                    .Alias
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(row.Alias.len());
                // HardwareInterface is the low bit of MIB_IF_ROW2's status flags.
                counters.interfaces.insert(
                    row.InterfaceLuid.Value,
                    (
                        String::from_utf16_lossy(&row.Alias[..end]),
                        row.InterfaceAndOperStatusFlags._bitfield & 1 != 0,
                    ),
                );
                counters.network.insert(
                    row.InterfaceLuid.Value,
                    NetworkCounterSnapshot::new(row.InOctets, row.OutOctets),
                );
            }
        }
        FreeMibTable(table.cast());
    }
    counters
}

fn luid(name: &str) -> Option<u64> {
    let mut parts = name.split_once("luid_")?.1.split('_');
    let mut part = || {
        u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16)
            .ok()
            .map(u64::from)
    };
    Some(part()? << 32 | part()?)
}
fn engine_loads(items: impl IntoIterator<Item = (String, f64)>) -> BTreeMap<u64, f64> {
    let mut engines = BTreeMap::new();
    for (name, v) in items {
        if let (Some(card), Some((_, engine))) = (luid(&name), name.split_once("_phys_")) {
            *engines.entry((card, engine.to_owned())).or_insert(0.0) += v;
        }
    }
    let mut cards = BTreeMap::new();
    for ((card, _), v) in engines {
        let value = cards.entry(card).or_insert(0.0_f64);
        *value = (*value).max((v / 100.0).clamp(0.0, 1.0));
    }
    cards
}

#[derive(Default)]
pub struct Reader {
    query: PDH_HQUERY,
    counters: [PDH_HCOUNTER; 8],
}
impl Reader {
    pub fn new() -> Self {
        Self::open(0..8)
    }
    fn open(indices: std::ops::Range<usize>) -> Self {
        let mut r = Self::default();
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut r.query) != 0 {
                return r;
            }
            for (i, (counter, path)) in r
                .counters
                .iter_mut()
                .zip([
                    w!(r"\GPU Engine(*)\Utilization Percentage"),
                    w!(r"\GPU Adapter Memory(*)\Dedicated Usage"),
                    w!(r"\GPU Adapter Memory(*)\Shared Usage"),
                    w!(r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
                    w!(r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
                    w!(r"\PhysicalDisk(*)\% Idle Time"),
                    w!(r"\LogicalDisk(*)\Free Megabytes"),
                    w!(r"\Processor Information(*)\% Processor Time"),
                ])
                .enumerate()
            {
                if !indices.contains(&i) {
                    continue;
                }
                if PdhAddEnglishCounterW(r.query, path, 0, counter) != 0 {
                    *counter = Default::default();
                }
            }
        }
        r
    }
    pub fn sample(&mut self) -> Counters {
        let mut out = Counters {
            cpu: cpu(),
            memory: memory(),
            ..network()
        };
        self.collect(&mut out);
        out
    }
    fn collect(&mut self, out: &mut Counters) {
        if self.query.is_invalid() || unsafe { PdhCollectQueryData(self.query) } != 0 {
            return;
        }
        out.gpu = engine_loads(values(self.counters[0]));
        let memory = |i: usize| {
            values(self.counters[i])
                .into_iter()
                .filter_map(|(k, v)| Some((luid(&k)?, v)))
                .collect()
        };
        out.dedicated = memory(1);
        out.shared = memory(2);
        for (name, value) in values(self.counters[7]) {
            if let Some((group, logical)) = name.split_once(',')
                && let (Ok(g), Ok(i)) = (group.parse::<u16>(), logical.parse::<u16>())
            {
                out.logical.insert((g, i), (value / 100.).clamp(0., 1.));
            }
        }
        let free: BTreeMap<_, _> = values(self.counters[6]).into_iter().collect();
        let mut mounted = BTreeMap::<char, std::collections::BTreeSet<u64>>::new();
        for i in 0..3 {
            for (name, v) in values(self.counters[3 + i]) {
                if let Some(id) = name
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                {
                    for drive in name.split_whitespace().skip(1) {
                        if let [letter, b':'] = drive.as_bytes()
                            && letter.is_ascii_alphabetic()
                        {
                            mounted.entry(*letter as char).or_default().insert(id);
                        }
                    }
                    out.disks.entry(id).or_default()[i] = Some(if i == 2 {
                        (1.0 - v / 100.0).clamp(0.0, 1.0)
                    } else {
                        v
                    });
                }
            }
        }
        for (letter, ids) in mounted {
            if let Some(size) = free.get(&format!("{letter}:"))
                && ids.len() == 1
            {
                out.free_gib
                    .entry(*ids.first().unwrap())
                    .or_default()
                    .push((letter, size / 1024.));
            }
        }
    }
}
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

// A slow native call cannot hold another device's slot or publish into a later round.
struct Source {
    tx: SyncSender<SyncSender<Counters>>,
    retry: Instant,
    failures: usize,
}
impl Source {
    fn spawn<F: FnMut() -> Counters + 'static>(
        name: &str,
        create: impl FnOnce() -> F + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel::<SyncSender<Counters>>(1);
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut read = create();
                while let Ok(reply) = rx.recv() {
                    let _ = reply.try_send(read());
                }
            });
        Self {
            tx,
            retry: Instant::now(),
            failures: 0,
        }
    }
    fn request(&mut self) -> Option<Receiver<Counters>> {
        if Instant::now() < self.retry {
            return None;
        }
        let (reply, rx) = mpsc::sync_channel(1);
        if self.tx.try_send(reply).is_err() {
            self.timeout();
            return None;
        }
        Some(rx)
    }
    fn timeout(&mut self) {
        let seconds = [2, 5, 15][self.failures.min(2)];
        self.retry = Instant::now() + Duration::from_secs(seconds);
        self.failures += 1;
    }
    fn finish(&mut self, rx: Option<Receiver<Counters>>, deadline: Instant) -> Option<Counters> {
        let rx = rx?;
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(data) => {
                self.failures = 0;
                Some(data)
            }
            Err(_) => {
                self.timeout();
                None
            }
        }
    }
}
pub struct Sources {
    gpu: Source,
    logical: Source,
    disk: Source,
    net: Source,
}
impl Default for Sources {
    fn default() -> Self {
        let pdh = |name: &str, range| {
            Source::spawn(name, move || {
                let mut reader = Reader::open(range);
                move || {
                    let mut out = Counters::default();
                    reader.collect(&mut out);
                    out
                }
            })
        };
        Self {
            gpu: pdh("metrics-gpu", 0..3),
            disk: pdh("metrics-disk", 3..7),
            logical: pdh("metrics-logical", 7..8),
            net: Source::spawn("metrics-network", || network),
        }
    }
}
impl Sources {
    pub fn sample(&mut self) -> Counters {
        // Share a single half-period deadline; fast results wait in their own one-shot channels.
        let deadline = Instant::now() + Duration::from_millis(500);
        let gpu = self.gpu.request();
        let logical = self.logical.request();
        let disk = self.disk.request();
        let net = self.net.request();
        let mut out = Counters {
            cpu: cpu(),
            memory: memory(),
            ..Default::default()
        };
        if let Some(g) = self.gpu.finish(gpu, deadline) {
            out.gpu = g.gpu;
            out.dedicated = g.dedicated;
            out.shared = g.shared;
        }
        if let Some(d) = self.disk.finish(disk, deadline) {
            out.disks = d.disks;
            out.free_gib = d.free_gib;
        }
        if let Some(c) = self.logical.finish(logical, deadline) {
            out.logical = c.logical;
        }
        if let Some(n) = self.net.finish(net, deadline) {
            out.interfaces = n.interfaces;
            out.network = n.network;
        }
        out
    }
}

#[test]
fn stalled_counter_cannot_use_another_sources_reply_or_retry_immediately() {
    let (release, wait) = mpsc::channel();
    let mut slow = Source::spawn("stalled", move || {
        move || {
            let _ = wait.recv();
            Counters::default()
        }
    });
    let mut fast = Source::spawn("healthy", || Counters::default);
    let a = slow.request();
    let b = fast.request();
    assert!(slow.finish(a, Instant::now()).is_none());
    assert!(
        fast.finish(b, Instant::now() + Duration::from_secs(2))
            .is_some()
    );
    assert!(slow.request().is_none());
    release.send(()).unwrap();
}
impl Drop for Reader {
    fn drop(&mut self) {
        if !self.query.is_invalid() {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}
fn values(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    if counter.is_invalid() {
        return Vec::new();
    }
    unsafe {
        let (mut size, mut count) = (0, 0);
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
            != PDH_MORE_DATA
            || size == 0
            || size > 16 * 1024 * 1024
        {
            return Vec::new();
        }
        let n = (size as usize).div_ceil(std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
        let mut items = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); n];
        if PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            Some(items.as_mut_ptr()),
        ) != 0
            || count as usize > n
        {
            return Vec::new();
        }
        items[..count as usize]
            .iter()
            .filter_map(|item| {
                let value = item.FmtValue;
                if value.CStatus > 1 || item.szName.is_null() {
                    return None;
                }
                let v = value.Anonymous.doubleValue;
                if !v.is_finite() || v < 0.0 {
                    return None;
                }
                Some((item.szName.to_string().ok()?, v))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn busiest_engine_sums_processes_without_combining_cards() {
        let loads = engine_loads([
            (
                "pid_1_luid_0x00000001_0x00000002_phys_0_eng_0_engtype_3D".into(),
                20.0,
            ),
            (
                "pid_2_luid_0x00000001_0x00000002_phys_0_eng_0_engtype_3D".into(),
                15.0,
            ),
            (
                "pid_2_luid_0x00000001_0x00000002_phys_0_eng_1_engtype_Copy".into(),
                8.0,
            ),
            (
                "pid_1_luid_0x00000001_0x00000003_phys_0_eng_0_engtype_3D".into(),
                90.0,
            ),
        ]);
        assert_eq!(loads[&0x100000002], 0.35);
        assert_eq!(loads[&0x100000003], 0.90);
    }
    #[test]
    #[ignore = "requires Windows desktop counters"]
    fn native_counters_are_readable() {
        let mut reader = Reader::new();
        let _ = reader.sample();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let v = reader.sample();
        assert!(v.cpu.is_some() && v.memory.is_some());
        println!(
            "GPU {} disk {} network {}",
            v.gpu.len(),
            v.disks.len(),
            v.network.len()
        );
    }
}

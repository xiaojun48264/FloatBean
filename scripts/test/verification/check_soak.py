"""Validate two independent eight-hour component runs. No desktop verdict."""
import csv
import json
import re
import sys
from pathlib import Path
from statistics import median


def read(path, count):
    with path.open(encoding="utf-8-sig", newline="") as f:
        rows = [{k: int(v) for k, v in row.items()} for row in csv.DictReader(f)]
    if len(rows) != count:
        raise ValueError(f"{path.name}: {len(rows)} of {count} samples")
    return rows


def summarize(rows, field, scale, resource):
    if len({row["pid"] for row in rows}) != 1:
        raise ValueError("process restarted")
    hourly = []
    for h in range(8):
        part = rows[h * 30:(h + 1) * 30]
        hourly.append(median(r[field] for r in part) / scale)
    return dict(hourly_median_mib=hourly, growth_mib=hourly[-1] - hourly[0],
                peak_mib=max(r[field] for r in rows) / scale,
                resource=resource, first=rows[0][resource],
                last=rows[-1][resource], peak=max(r[resource] for r in rows))


def main(root):
    exits = (root / "exit.log").read_text(encoding="utf-8-sig")
    elapsed = re.findall(r"test result: ok\. 1 passed; 0 failed; .*finished in ([\d.]+)s", exits)
    if (len(elapsed) != 2 or min(map(float, elapsed)) < 28800
            or "test tests::x11_fixture_capture ... ok" not in exits
            or "test monitor::tests::sampler_soak ... ok" not in exits):
        raise ValueError("missing successful eight-hour exits")
    ticks = read(root / "ticks.csv", 28800)
    idle = read(root / "idle.csv", 240)
    x11 = read(root / "soak.csv", 240)
    for i, tick in enumerate(ticks):
        if tick["second"] != i or not 0 <= tick["elapsed_ms"] - i * 1000 < 2000:
            raise ValueError(f"missed tick {i}")
        if i % 120 == 30 and tick["groups"] != 5:
            raise ValueError(f"incomplete telemetry at tick {i}")
    for i, (w, x) in enumerate(zip(idle, x11)):
        slot = i * 120000
        if (w["cycle"] != i + 1 or x["cycle"] != i + 1
                or not 40000 <= w["elapsed_ms"] - slot < 120000
                or not 0 <= x["start_ms"] - slot < 120000
                or not x["start_ms"] + 10000 <= x["idle_ms"] < slot + 120000
                or min(w["private_ws_bytes"], x["private_kib"]) <= 0):
            raise ValueError(f"invalid interval {i + 1}")
    result = {
        "windows_sampler_memory_frame": summarize(idle, "private_ws_bytes", 1048576, "handles"),
        "x11_capture": summarize(x11, "private_kib", 1024, "fd_count"),
        "sampler_read_p95_us": sorted(t["read_us"] for t in ticks)[27359],
        "x11_cycle_p95_ms": sorted(x["cycle_ms"] for x in x11)[227],
    }
    print(json.dumps(result, indent=2))
    if any(s["growth_mib"] > 20 for s in result.values() if isinstance(s, dict)):
        raise SystemExit("private resident memory growth exceeds 20 MiB")


if __name__ == "__main__":
    main(Path(sys.argv[1]))

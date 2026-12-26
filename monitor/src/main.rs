mod gpu;
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashSet, VecDeque},
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
fn read(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).unwrap_or_default()
}
fn number(p: impl AsRef<Path>) -> Option<u64> {
    read(p).trim().parse().ok()
}
fn files(p: &str) -> impl Iterator<Item = PathBuf> {
    glob::glob(p).into_iter().flatten().flatten()
}
fn command(args: &[&str]) -> Option<String> {
    let o = Command::new("/usr/bin/timeout")
        .arg("-k")
        .arg("0.3")
        .args(args)
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}
fn root_disks() -> BTreeSet<String> {
    fn resolve(p: &Path, seen: &mut HashSet<PathBuf>, out: &mut BTreeSet<String>) {
        let Ok(p) = p.canonicalize() else { return };
        if !seen.insert(p.clone()) {
            return;
        }
        let mut children = false;
        for f in fs::read_dir(p.join("slaves"))
            .into_iter()
            .flatten()
            .flatten()
        {
            children = true;
            resolve(&f.path(), seen, out)
        }
        if children {
            return;
        }
        if p.join("partition").exists() {
            if let Some(parent) = p.parent() {
                resolve(parent, seen, out)
            }
        } else if let Some(s) = p.file_name() {
            out.insert(s.to_string_lossy().to_string());
        }
    }
    let mut out = BTreeSet::new();
    if let Some(id) = command(&["2", "/usr/bin/findmnt", "-n", "-o", "MAJ:MIN", "/"]) {
        resolve(
            &Path::new("/sys/dev/block").join(id),
            &mut HashSet::new(),
            &mut out,
        )
    }
    out
}
type Pair = [u64; 2];
fn disks(s: &str, devices: &BTreeSet<String>) -> Option<Pair> {
    let mut total = None;
    for line in s.lines() {
        let mut cols = line.split_whitespace();
        if !devices.contains(cols.nth(2)?) {
            continue;
        }
        let r = cols.nth(2)?.parse::<u64>().ok()?;
        let w = cols.nth(3)?.parse::<u64>().ok()?;
        let sum = total.get_or_insert([0, 0]);
        sum[0] += r * 512;
        sum[1] += w * 512;
    }
    total
}
fn route(v4: &str, v6: &str) -> Option<String> {
    v4.lines()
        .filter_map(|l| {
            let mut c = l.split_whitespace();
            let name = c.next()?;
            if c.next()? != "00000000" || u32::from_str_radix(c.nth(1)?, 16).ok()? & 1 == 0 {
                return None;
            }
            Some((c.nth(2)?.parse::<u32>().ok()?, name))
        })
        .min()
        .map(|(_, s)| s.to_owned())
        .or_else(|| {
            v6.lines().find_map(|l| {
                let mut c = l.split_whitespace();
                if c.next()? != "00000000000000000000000000000000" || c.next()? != "00" {
                    return None;
                }
                let name = c.next_back()?;
                (name != "lo").then(|| name.to_owned())
            })
        })
}
fn net(name: &str) -> Option<Pair> {
    let p = Path::new("/sys/class/net").join(name).join("statistics");
    Some([number(p.join("rx_bytes"))?, number(p.join("tx_bytes"))?])
}
fn rates(now: Option<Pair>, old: Option<Pair>, secs: f64) -> [Option<f64>; 2] {
    match (now, old) {
        (Some(a), Some(b)) => {
            [0, 1].map(|i| Some(a[i].saturating_sub(b[i]) as f64 / secs.max(0.001)))
        }
        _ => [None, None],
    }
}
#[derive(Clone, Copy, Debug)]
struct Ticks {
    total: u64,
    idle: u64,
    kernel: u64,
}
fn ticks(line: &str) -> Option<Ticks> {
    let mut f = line.split_whitespace().skip(1);
    let mut v = [0u64; 8];
    for n in &mut v {
        *n = f.next()?.parse().ok()?
    }
    Some(Ticks {
        total: v.iter().sum(),
        idle: v[3] + v[4],
        kernel: v[2] + v[5] + v[6],
    })
}
fn load(a: Ticks, b: Ticks) -> Option<[f64; 2]> {
    let total = a.total.checked_sub(b.total)?;
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(a.idle.saturating_sub(b.idle));
    let k = a.kernel.saturating_sub(b.kernel).min(busy);
    Some([busy, k].map(|x| 100. * x as f64 / total as f64))
}
#[derive(Default)]
struct Sensors {
    freq: Vec<PathBuf>,
    temps: Vec<(bool, PathBuf)>,
}
impl Sensors {
    fn scan() -> Self {
        let mut s = Self {
            freq: files("/sys/devices/system/cpu/cpufreq/policy*/scaling_cur_freq").collect(),
            ..Self::default()
        };
        for hw in files("/sys/class/hwmon/hwmon*") {
            if !matches!(
                read(hw.join("name")).trim(),
                "coretemp" | "k10temp" | "zenpower" | "cpu_thermal"
            ) {
                continue;
            }
            for p in files(&format!("{}/temp*_input", hw.display())) {
                let label = read(p.to_string_lossy().replace("_input", "_label"));
                s.temps.push((
                    label.contains("Package") || matches!(label.trim(), "Tctl" | "Tdie"),
                    p,
                ));
            }
        }
        s
    }
    fn temperature(&self) -> Option<f64> {
        self.temps
            .iter()
            .filter_map(|(preferred, p)| {
                let v = number(p)?;
                (0 < v && v < 150000).then_some((*preferred, v))
            })
            .max()
            .map(|(_, v)| v as f64 / 1000.)
    }
    fn freq(&self) -> Option<f64> {
        let mut n = 0;
        let mut sum = 0;
        for f in &self.freq {
            if let Some(v) = number(f).filter(|v| *v > 0) {
                n += 1;
                sum += v
            }
        }
        (n > 0).then(|| sum as f64 / n as f64 / 1e6)
    }
}
fn memory(s: &str) -> [u64; 4] {
    let value = |key: &str| {
        s.lines()
            .find_map(|l| {
                l.strip_prefix(key)?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .map(|x| x * 1024)
    };
    let total = value("MemTotal:").unwrap_or(0);
    let avail = value("MemAvailable:")
        .or_else(|| value("MemFree:"))
        .unwrap_or(0);
    [
        total,
        total.saturating_sub(avail),
        value("Committed_AS:").unwrap_or(0),
        value("Dirty:").unwrap_or(0),
    ]
}
struct Snapshot {
    at: Instant,
    cpu: Vec<Ticks>,
    disk: Option<Pair>,
    interface: Option<String>,
    network: Option<Pair>,
}
impl Snapshot {
    fn new(dev: &BTreeSet<String>) -> Self {
        let at = Instant::now();
        let cpu = read("/proc/stat")
            .lines()
            .take_while(|l| l.starts_with("cpu"))
            .filter_map(ticks)
            .collect();
        let disk = disks(&read("/proc/diskstats"), dev);
        let interface = route(&read("/proc/net/route"), "")
            .or_else(|| route("", &read("/proc/net/ipv6_route")));
        let network = interface.as_deref().and_then(net);
        Self {
            at,
            cpu,
            disk,
            interface,
            network,
        }
    }
}
fn frame(
    dev: &BTreeSet<String>,
    s: &Sensors,
    g: &mut gpu::Sampler,
    now: &Snapshot,
    prev: Option<&Snapshot>,
) -> (Value, Value) {
    let seconds = prev
        .map(|p| now.at.duration_since(p.at).as_secs_f64())
        .unwrap_or(1.);
    let cpus: Vec<_> = now
        .cpu
        .iter()
        .zip(prev.into_iter().flat_map(|p| p.cpu.iter()))
        .map(|(a, b)| load(*a, *b))
        .collect();
    let usage = cpus.first().copied().flatten().map(|v| v[0]);
    let [r, w] = rates(now.disk, prev.and_then(|p| p.disk), seconds);
    let [down, up] = rates(
        now.network,
        prev.filter(|p| p.interface == now.interface)
            .and_then(|p| p.network),
        seconds,
    );
    let wifi = now.interface.as_ref().is_some_and(|i| {
        Path::new("/sys/class/net")
            .join(i)
            .join("wireless")
            .exists()
    });
    let [total, used, committed, dirty] = memory(&read("/proc/meminfo"));
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    let sample = g.sample();
    let gpu = json!({
        "identity":sample.identity, "name":sample.name, "integrated":sample.integrated,
        "usage":sample.usage, "temperature":sample.temperature,
        "used_mib":sample.used_mib, "total_mib":sample.total_mib,
        "frequency_mhz":sample.core, "memory_mhz":sample.vram,
        "max_memory_mhz":sample.max_vram,"power_mw":sample.power,"limit_mw":sample.limit
    });
    let history = json!({"time":time,"cpu":cpus,"memory":[total,used,committed,dirty],"gpu":gpu["usage"],"name":gpu["name"],"gpu_id":gpu["identity"]});
    (
        json!({"timestamp":time,"cpu":{"usage":usage,"temperature":s.temperature(),"frequency_ghz":s.freq()},
 "memory":{"total":total,"used":used,"usage":100.*used as f64/total.max(1) as f64},
 "disk":{"devices":dev,"read":r,"write":w},"network":{"interface":now.interface,"wifi":wifi,"down":down,"up":up},"gpu":gpu}),
        history,
    )
}
// Only the GNOME-owned collector publishes. Atomic replacement keeps readers
// independent of the sidebar and avoids exposing partial frames.
fn publish(dir: &Path, history: &VecDeque<Value>) -> io::Result<()> {
    let tmp = dir.join(format!("randy-monitor-{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = file
        .write_all(&serde_json::to_vec(history)?)
        .and_then(|_| fs::rename(&tmp, dir.join("randy-monitor-v1.json")));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn main() {
    let mut args = std::env::args().skip(1);
    let mut count = 0u64;
    let mut share = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--once" => count = 1,
            "--samples" => {
                count = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .expect("--samples N")
            }
            "--share" => share = true,
            _ => {
                eprintln!("randy-monitor [--once | --samples N] [--share]");
                std::process::exit(2)
            }
        }
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| share && p.is_absolute());
    let dev = root_disks();
    let mut gpu = gpu::Sampler::default();
    let mut sensors = Sensors::scan();
    let mut history: VecDeque<Value> = VecDeque::with_capacity(60);
    let mut prev = None;
    let mut out = io::stdout().lock();
    for index in 1u64.. {
        let start = Instant::now();
        if index % 60 == 0 {
            sensors = Sensors::scan()
        }
        let snapshot = Snapshot::new(&dev);
        let (data, point) = frame(&dev, &sensors, &mut gpu, &snapshot, prev.as_ref());
        if writeln!(out, "{data}").and_then(|_| out.flush()).is_err() {
            break;
        }
        if let Some(dir) = dir.as_ref() {
            if history
                .back()
                .is_some_and(|v| v["gpu_id"] != point["gpu_id"])
            {
                for old in &mut history {
                    old["gpu"] = Value::Null;
                }
            }
            if history.len() >= 60 {
                history.pop_front();
            }
            history.push_back(point);
            if let Err(e) = publish(dir, &history) {
                if index == 1 {
                    eprintln!("history: {e}")
                }
            }
        }
        prev = Some(snapshot);
        if index == count {
            break;
        }
        std::thread::sleep(
            Duration::from_secs(1)
                .saturating_sub(start.elapsed())
                .max(Duration::from_millis(50)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_idle_includes_io_wait() {
        let a = ticks("cpu 0 0 0 0 0 0 0 0 0 0").unwrap();
        let b = ticks("cpu 15 5 15 40 10 5 5 5 900 100").unwrap();
        assert_eq!(load(b, a), Some([50., 25.]));
        assert_eq!(load(a, b), None);
        assert_eq!(load(a, a), None);
    }
    #[test]
    fn counters_handle_first_sample_and_reset() {
        assert_eq!(rates(Some([200, 0]), None, 1.), [None, None]);
        assert_eq!(
            rates(Some([200, 0]), Some([100, 30]), 2.),
            [Some(50.), Some(0.)]
        );
    }
    #[test]
    fn memory_fallback() {
        assert_eq!(
            memory("MemTotal: 10 kB\nMemFree: 2 kB"),
            [10240, 8192, 0, 0]
        );
        assert_eq!(
            memory("MemTotal: 10 kB\nMemAvailable: 4 kB\nMemFree: 2 kB")[1],
            6144
        );
    }
    #[test]
    fn disk_sectors() {
        let dev = BTreeSet::from(["sda".to_owned(), "sdb".to_owned()]);
        assert_eq!(
            disks(
                "8 0 sda 1 2 3 4 5 6 7\n8 1 sda1 1 2 3 4 5 6 7\n8 16 sdb 1 2 2 4 5 6 3",
                &dev
            ),
            Some([2560, 5120])
        );
    }
    #[test]
    fn route_priority() {
        assert_eq!(
            route(
                "wlan0 00000000 00 0003 0 0 200\neth0 00000000 00 0003 0 0 10",
                ""
            )
            .as_deref(),
            Some("eth0")
        );
        assert_eq!(
            route("", "00000000000000000000000000000000 00 0 0 0 0 0 0 0 eth1").as_deref(),
            Some("eth1")
        );
        assert!(route("", "").is_none());
    }
    #[test]
    fn publish_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("randy-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("randy-monitor-v1.json");
        for n in 1..=2 {
            publish(&dir, &VecDeque::from([json!(n)])).unwrap();
            assert_eq!(read(&file), format!("[{n}]"));
        }
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

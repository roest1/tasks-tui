//! How hot the processor and the drives are, how often the processor slowed
//! itself for it, how fast the processor and the fans run, and what the machine
//! draws from its battery, from the files the kernel's drivers
//! keep under `/sys`. None of them needs root.
//!
//! What a sensor is called differs from one maker to the next, and from one
//! laptop to the next. A temperature that cannot be found is `None`, and so is
//! a limit nobody gave.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Heat {
    /// The processor, in °C: the whole package where its driver says so, or
    /// else its hottest sensor.
    pub cpu: Option<f64>,
    /// The temperature its maker says it must not reach.
    pub cpu_limit: Option<f64>,
    /// The mean speed of its CPUs now, and the most they can run at, in MHz.
    /// On x86 the kernel works out "now" from the processor's own counters.
    pub mhz: Option<f64>,
    pub max_mhz: Option<f64>,
    /// What each CPU has counted of its package being too hot, by CPU number.
    /// Empty where nothing counts it: Intel's processors do.
    pub throttled: Vec<(usize, Throttled)>,
    /// Drives that report a temperature, by their kernel name.
    pub disks: Vec<Drive>,
    /// Not filled in by `read`: see `fans`.
    pub fans: Vec<Fan>,
    /// `None` on a machine with no battery.
    pub battery: Option<Battery>,
}

/// How often a processor slowed itself for heat, since the machine started.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Throttled {
    pub times: u64,
    /// `None` on a kernel older than 5.6. One that is still going on is not in it.
    pub total: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fan {
    /// What its driver calls it, or else the driver's own name.
    pub name: String,
    /// 0 for one that stands still, and for a socket with no fan on it: most
    /// boards do not tell the two apart.
    pub rpm: u64,
}

/// Every battery of the machine, as one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    /// Running on it, and not on mains.
    pub draining: bool,
    /// What the whole machine draws from it, in watts. Only while draining:
    /// on mains it is what goes in, which is another thing.
    pub watts: Option<f64>,
    pub percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    pub name: String,
    pub celsius: f64,
    pub limit: Option<f64>,
}

impl Heat {
    /// Within this of its limit, the processor is near it.
    pub const NEAR: f64 = 5.0;

    pub fn hot(&self) -> bool {
        matches!((self.cpu, self.cpu_limit), (Some(t), Some(l)) if t >= l - Self::NEAR)
    }

    /// What the CPU with the most time in it has counted. Each keeps its own
    /// count of the one package, so a sum would count one slowing down once for
    /// every CPU. The highest count is wrong too: a CPU counts the same one
    /// again at each interrupt for its own core, and that ends its timer early.
    /// The lowest may be 0, where only one CPU is sent the package's interrupts.
    /// With no time to go by, it is the highest count.
    pub fn throttled(&self) -> Option<Throttled> {
        let all = self.throttled.iter().map(|t| t.1);
        all.max_by_key(|t| (t.total, t.times))
    }

    /// How many times more it began to than in an earlier reading, by the CPU
    /// whose time rose the most, for the reasons `throttled` gives. 0 while one
    /// that began before that reading goes on. It catches what lasts some
    /// milliseconds, which a temperature read now and then does not.
    pub fn throttled_since(&self, old: &Heat) -> u64 {
        let more = self.throttled.iter().filter_map(|(cpu, now)| {
            let (_, before) = old.throttled.iter().find(|t| t.0 == *cpu)?;
            let longer = now.total.unwrap_or_default();
            let longer = longer.saturating_sub(before.total.unwrap_or_default());
            Some((longer, now.times.saturating_sub(before.times)))
        });
        // On a machine with two processors, the other's time may be what rose.
        let began = more.filter(|(_, times)| *times > 0);
        began.max().map_or(0, |(_, times)| times)
    }
}

/// One sensor chip under `/sys/class/hwmon`.
struct Chip {
    dir: PathBuf,
    name: String,
}

impl Chip {
    /// `tempN_input` and the rest of N, in °C, with its label.
    fn temps(&self) -> Vec<(String, f64, Option<f64>)> {
        let Ok(files) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut names: Vec<String> = files
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("temp") && n.ends_with("_input"))
            .collect();
        names.sort();
        for input in names {
            let n = &input[..input.len() - "_input".len()];
            let Some(t) = milli(&self.dir.join(&input)) else {
                continue;
            };
            let label = word(&self.dir.join(format!("{n}_label"))).unwrap_or_default();
            let limit = milli(&self.dir.join(format!("{n}_crit")))
                .or_else(|| milli(&self.dir.join(format!("{n}_max"))))
                // Some drivers say 0, or a number nothing could survive.
                .filter(|l| (40.0..200.0).contains(l));
            out.push((label, t, limit));
        }
        out
    }

    /// What the kernel calls the device the chip is on: `nvme0`, `sda`.
    fn device(&self) -> String {
        let device = self.dir.join("device");
        // A SATA drive's sensor is on its SCSI address; the disk is below.
        if let Some(disk) = first(&device.join("block")) {
            return disk;
        }
        let link = fs::read_link(&device).ok();
        let name = link.as_deref().and_then(Path::file_name);
        name.map_or(self.name.clone(), |n| n.to_string_lossy().into_owned())
    }
}

/// The processors' own sensor drivers, and what their package is called.
const CPU_CHIPS: [(&str, &[&str]); 5] = [
    ("coretemp", &["Package id 0"]),
    ("k10temp", &["Tdie", "Tctl"]),
    ("zenpower", &["Tdie", "Tctl"]),
    ("cpu_thermal", &[]),
    ("soc_thermal", &[]),
];

pub fn read(sys: &Path) -> Heat {
    let chips = chips(&sys.join("class/hwmon"));
    let mut heat = Heat::default();
    for (driver, package) in CPU_CHIPS {
        let Some(chip) = chips.iter().find(|c| c.name == driver) else {
            continue;
        };
        let temps = chip.temps();
        let named = package
            .iter()
            .find_map(|p| temps.iter().find(|t| t.0 == *p));
        let hottest = temps.iter().max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((_, t, limit)) = named.or(hottest) {
            (heat.cpu, heat.cpu_limit) = (Some(*t), *limit);
            break;
        }
    }
    if heat.cpu.is_none() {
        heat.cpu = zone(&sys.join("class/thermal"), "x86_pkg_temp");
    }
    for chip in chips
        .iter()
        .filter(|c| c.name == "nvme" || c.name == "drivetemp")
    {
        // An NVMe drive's first sensor is the one it goes by: `Composite`.
        if let Some((_, celsius, limit)) = chip.temps().into_iter().next() {
            heat.disks.push(Drive {
                name: chip.device(),
                celsius,
                limit,
            });
        }
    }
    heat.disks.sort_by(|a, b| a.name.cmp(&b.name));
    (heat.mhz, heat.max_mhz) = speed(&sys.join("devices/system/cpu"));
    heat.throttled = throttled(&sys.join("devices/system/cpu"));
    heat.battery = battery(&sys.join("class/power_supply"));
    heat
}

/// Every fan a driver reports. Apart from `read` because it can be slow: a Dell
/// desktop's firmware took 7 to 13 ms for each fan (2026-12-29).
pub fn fans(sys: &Path) -> Vec<Fan> {
    let mut out = Vec::new();
    for chip in chips(&sys.join("class/hwmon")) {
        // Not in the order of their names: 10 would come before 2.
        for n in 1..=MOST_FANS {
            let Some(rpm) = word(&chip.dir.join(format!("fan{n}_input")))
                .and_then(|w| w.parse().ok())
                // What a ThinkPad says for a moment while its fan starts.
                .filter(|&rpm| rpm != 65535)
            else {
                continue;
            };
            let name = word(&chip.dir.join(format!("fan{n}_label")));
            let name = name.unwrap_or_else(|| chip.name.clone());
            out.push(Fan { name, rpm });
        }
    }
    out
}

/// The highest number looked for on one chip: above what a server board's has,
/// and cheap, as a file that is not there costs microseconds.
const MOST_FANS: usize = 16;

fn throttled(cpus: &Path) -> Vec<(usize, Throttled)> {
    let numbered = numbered(cpus).into_iter().filter_map(|(n, dir)| {
        let count = |f: &str| word(&dir.join("thermal_throttle").join(f))?.parse().ok();
        let times = count("package_throttle_count")?;
        let total = count("package_throttle_total_time_ms").map(Duration::from_millis);
        Some((n, Throttled { times, total }))
    });
    numbered.collect()
}

/// The folder of each CPU, with its number.
fn numbered(cpus: &Path) -> Vec<(usize, PathBuf)> {
    let Ok(dir) = fs::read_dir(cpus) else {
        return Vec::new();
    };
    let cpu = |e: fs::DirEntry| {
        let name = e.file_name().into_string().ok()?;
        Some((name.strip_prefix("cpu")?.parse().ok()?, e.path()))
    };
    dir.flatten().filter_map(cpu).collect()
}

fn battery(supplies: &Path) -> Option<Battery> {
    let mut found: Option<Battery> = None;
    let (mut now, mut full) = (0.0, 0.0);
    for e in fs::read_dir(supplies).ok()?.flatten() {
        let dir = e.path();
        // A mouse's battery is a battery too, and not what the machine runs on.
        if word(&dir.join("type")).as_deref() != Some("Battery")
            || word(&dir.join("scope")).as_deref() == Some("Device")
        {
            continue;
        }
        let number = |f: &str| word(&dir.join(f))?.parse::<f64>().ok();
        let b = found.get_or_insert_with(Battery::default);
        let draining = word(&dir.join("status")).as_deref() == Some("Discharging");
        b.draining |= draining;
        // Microwatts, or microamps at microvolts. Some drivers say the draw
        // as a negative number.
        let watts = number("power_now")
            .or_else(|| Some(number("current_now")? * number("voltage_now")? / 1e6))
            .map(|uw| uw.abs() / 1e6);
        if let (true, Some(w)) = (draining, watts) {
            b.watts = Some(b.watts.unwrap_or(0.0) + w);
        }
        if let (Some(n), Some(f)) = (
            number("energy_now").or_else(|| number("charge_now")),
            number("energy_full").or_else(|| number("charge_full")),
        ) {
            (now, full) = (now + n, full + f);
        }
    }
    let mut b = found?;
    b.percent = (full > 0.0).then(|| now / full * 100.0);
    Some(b)
}

fn chips(hwmon: &Path) -> Vec<Chip> {
    let Ok(dir) = fs::read_dir(hwmon) else {
        return Vec::new();
    };
    let mut chips: Vec<Chip> = dir
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let name = word(&dir.join("name"))?;
            Some(Chip { dir, name })
        })
        .collect();
    chips.sort_by(|a, b| a.dir.cmp(&b.dir));
    chips
}

/// A thermal zone of this type, in °C.
fn zone(thermal: &Path, kind: &str) -> Option<f64> {
    fs::read_dir(thermal).ok()?.flatten().find_map(|e| {
        let dir = e.path();
        (word(&dir.join("type"))? == kind).then_some(())?;
        milli(&dir.join("temp"))
    })
}

/// The mean of every CPU's speed now, and of the most each can do, in MHz.
fn speed(cpus: &Path) -> (Option<f64>, Option<f64>) {
    let (mut now, mut max) = (Vec::new(), Vec::new());
    for (_, dir) in numbered(cpus) {
        let freq = dir.join("cpufreq");
        let khz = |f: &str| word(&freq.join(f))?.parse::<f64>().ok();
        if let (Some(cur), Some(top)) = (khz("scaling_cur_freq"), khz("cpuinfo_max_freq")) {
            now.push(cur / 1000.0);
            max.push(top / 1000.0);
        }
    }
    let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    (mean(&now), mean(&max))
}

fn word(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    Some(text.trim().to_string()).filter(|w| !w.is_empty())
}

/// A file in thousandths, as degrees.
fn milli(path: &Path) -> Option<f64> {
    Some(word(path)?.parse::<f64>().ok()? / 1000.0)
}

fn first(dir: &Path) -> Option<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder made to look like `/sys`, under the test's own name.
    fn sys(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tasks-heat-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn put(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{text}\n")).unwrap();
    }

    #[test]
    fn the_package_is_the_processors_temperature() {
        let root = sys("intel");
        let chip = root.join("class/hwmon/hwmon3");
        put(chip.join("name"), "coretemp");
        put(chip.join("temp1_label"), "Package id 0");
        put(chip.join("temp1_input"), "81000");
        put(chip.join("temp1_crit"), "100000");
        put(chip.join("temp2_label"), "Core 0");
        put(chip.join("temp2_input"), "90000");
        // A board sensor is not the processor's.
        put(root.join("class/hwmon/hwmon0/name"), "acpitz");
        put(root.join("class/hwmon/hwmon0/temp1_input"), "99000");
        let nvme = root.join("class/hwmon/hwmon5");
        put(nvme.join("name"), "nvme");
        put(nvme.join("temp1_label"), "Composite");
        put(nvme.join("temp1_input"), "47850");
        put(nvme.join("temp1_crit"), "84850");
        fs::create_dir_all(root.join("devices/nvme0")).unwrap();
        std::os::unix::fs::symlink("../../../devices/nvme0", nvme.join("device")).unwrap();
        for (cpu, cur) in [(0, "1200000"), (1, "3600000")] {
            let freq = root.join(format!("devices/system/cpu/cpu{cpu}/cpufreq"));
            put(freq.join("scaling_cur_freq"), cur);
            put(freq.join("cpuinfo_max_freq"), "4800000");
        }
        put(root.join("devices/system/cpu/cpufreq/boost"), "1");

        let heat = read(&root);
        assert_eq!((heat.cpu, heat.cpu_limit), (Some(81.0), Some(100.0)));
        assert_eq!((heat.mhz, heat.max_mhz), (Some(2400.0), Some(4800.0)));
        assert_eq!(
            heat.disks,
            [Drive {
                name: "nvme0".into(),
                celsius: 47.85,
                limit: Some(84.85)
            }]
        );
        assert!(!heat.hot());
        let near = Heat {
            cpu: Some(96.0),
            ..heat
        };
        assert!(near.hot());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn amds_die_and_a_zone_when_there_is_no_chip() {
        let root = sys("amd");
        let chip = root.join("class/hwmon/hwmon1");
        put(chip.join("name"), "k10temp");
        put(chip.join("temp1_label"), "Tctl");
        put(chip.join("temp1_input"), "72000");
        put(chip.join("temp3_label"), "Tccd1");
        put(chip.join("temp3_input"), "75000");
        let heat = read(&root);
        assert_eq!((heat.cpu, heat.cpu_limit), (Some(72.0), None));
        assert!(!heat.hot());
        fs::remove_dir_all(&chip).unwrap();

        put(root.join("class/thermal/thermal_zone0/type"), "acpitz");
        put(root.join("class/thermal/thermal_zone0/temp"), "40000");
        put(
            root.join("class/thermal/thermal_zone1/type"),
            "x86_pkg_temp",
        );
        put(root.join("class/thermal/thermal_zone1/temp"), "66000");
        assert_eq!(read(&root).cpu, Some(66.0));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_battery_says_what_the_machine_draws_from_it() {
        let root = sys("battery");
        let supplies = root.join("class/power_supply");
        let bat = supplies.join("BAT0");
        put(bat.join("type"), "Battery");
        put(bat.join("status"), "Discharging");
        put(bat.join("power_now"), "12340000");
        put(bat.join("energy_now"), "32000000");
        put(bat.join("energy_full"), "50000000");
        put(supplies.join("AC/type"), "Mains");
        put(supplies.join("hidpp_battery_0/type"), "Battery");
        put(supplies.join("hidpp_battery_0/scope"), "Device");
        put(supplies.join("hidpp_battery_0/status"), "Discharging");
        put(supplies.join("hidpp_battery_0/power_now"), "500000");
        let b = read(&root).battery.unwrap();
        assert!(b.draining);
        assert!((b.watts.unwrap() - 12.34).abs() < 1e-9);
        assert_eq!(b.percent, Some(64.0));

        // On mains, what goes in is not what the machine draws.
        put(bat.join("status"), "Charging");
        let b = read(&root).battery.unwrap();
        assert_eq!((b.draining, b.watts), (false, None));

        // In amps and volts, and below zero.
        fs::remove_file(bat.join("power_now")).unwrap();
        put(bat.join("status"), "Discharging");
        put(bat.join("current_now"), "-1000000");
        put(bat.join("voltage_now"), "11500000");
        assert_eq!(read(&root).battery.unwrap().watts, Some(11.5));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn slowing_down_for_heat_is_counted_once_for_the_package() {
        let root = sys("throttled");
        let count = |cpu: usize, times: &str, ms: &str| {
            let dir = root.join(format!("devices/system/cpu/cpu{cpu}/thermal_throttle"));
            put(dir.join("package_throttle_count"), times);
            put(dir.join("package_throttle_total_time_ms"), ms);
        };
        // CPU 1 counted some of them again for its own core, and has less time.
        // CPU 2 is sent no interrupt for the package.
        count(0, "10", "900");
        count(1, "40", "500");
        count(2, "0", "0");
        let old = read(&root);
        let longest = Throttled {
            times: 10,
            total: Some(Duration::from_millis(900)),
        };
        assert_eq!(old.throttled(), Some(longest));
        assert_eq!(old.throttled_since(&old), 0);

        // Neither the most any CPU counted, nor all added up.
        count(0, "12", "960");
        count(1, "45", "530");
        let new = read(&root);
        assert_eq!(new.throttled_since(&old), 2);
        // One that goes on has no time yet, and is news only as it begins.
        count(0, "13", "960");
        count(1, "46", "530");
        let going_on = read(&root);
        assert_eq!(going_on.throttled_since(&new), 1);
        assert_eq!(read(&root).throttled_since(&going_on), 0);
        // With no count to compare with, nothing is known to have happened.
        assert_eq!(new.throttled_since(&Heat::default()), 0);

        // A kernel that keeps no time.
        for cpu in 0..3 {
            let dir = root.join(format!("devices/system/cpu/cpu{cpu}/thermal_throttle"));
            fs::remove_file(dir.join("package_throttle_total_time_ms")).unwrap();
        }
        let untimed = Throttled {
            times: 46,
            total: None,
        };
        assert_eq!(read(&root).throttled(), Some(untimed));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fans_go_by_their_label_or_their_driver() {
        let root = sys("fans");
        let dell = root.join("class/hwmon/hwmon2");
        put(dell.join("name"), "dell_smm");
        put(dell.join("fan1_label"), "Processor Fan");
        put(dell.join("fan1_input"), "2648");
        put(dell.join("fan10_input"), "0");
        put(dell.join("fan2_input"), "723");
        let thinkpad = root.join("class/hwmon/hwmon3");
        put(thinkpad.join("name"), "thinkpad");
        put(thinkpad.join("fan1_input"), "65535");
        let fan = |name: &str, rpm| Fan {
            name: name.into(),
            rpm,
        };
        assert_eq!(
            fans(&root),
            [
                fan("Processor Fan", 2648),
                fan("dell_smm", 723),
                fan("dell_smm", 0)
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nothing_found_is_not_measured() {
        let heat = read(Path::new("/nonexistent"));
        assert_eq!(heat, Heat::default());
        assert_eq!(heat.throttled(), None);
        assert!(fans(Path::new("/nonexistent")).is_empty());
        assert!(!heat.hot());
    }
}

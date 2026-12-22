//! How hot the processor and the drives are, and how fast the processor runs,
//! from the files the kernel's sensor drivers keep under `/sys`. None of them
//! needs root.
//!
//! What a sensor is called differs from one maker to the next, and from one
//! laptop to the next. A temperature that cannot be found is `None`, and so is
//! a limit nobody gave.

use std::fs;
use std::path::{Path, PathBuf};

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
    /// Drives that report a temperature, by their kernel name.
    pub disks: Vec<Drive>,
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
    heat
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
    let Ok(dir) = fs::read_dir(cpus) else {
        return (None, None);
    };
    let (mut now, mut max) = (Vec::new(), Vec::new());
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let n = name.strip_prefix("cpu").unwrap_or_default();
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let freq = e.path().join("cpufreq");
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
    fn nothing_found_is_not_measured() {
        let heat = read(Path::new("/nonexistent"));
        assert_eq!(heat, Heat::default());
        assert!(!heat.hot());
    }
}

//! `tasks --check`: every reading once, and whether it was measured here. A
//! dash on the screen says only that something was not; this says why.
//!
//! Plain text for a pipe or a bug report. It names no process, folder or
//! command line, so what it prints can be pasted anywhere.

use crate::collect::Sample;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Measured,
    /// Measured for some and not others, as it should be: another user's
    /// processes hide what they do.
    Partly,
    /// Not measured, and it could be on this machine.
    Missing,
    /// Nothing of the kind here to measure: no card, no battery.
    None,
}

impl Said {
    fn word(self) -> &'static str {
        match self {
            Said::Measured => "measured",
            Said::Partly => "partly",
            Said::Missing => "missing",
            Said::None => "none here",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub what: &'static str,
    pub said: Said,
    pub why: String,
}

fn line(what: &'static str, said: Said, why: impl Into<String>) -> Line {
    Line {
        what,
        said,
        why: why.into(),
    }
}

/// What the cards' libraries said: NVIDIA's count, or why it could not be
/// asked, and how many AMD cards there are.
pub struct Cards {
    pub nvidia: Result<u32, String>,
    pub amd: usize,
}

/// `n of all`, and whether that is all, some or none.
fn share(n: usize, all: usize) -> (Said, String) {
    let said = match n {
        0 => Said::Missing,
        n if n == all => Said::Measured,
        _ => Said::Partly,
    };
    (said, format!("{n} of {all}"))
}

pub fn lines(s: &Sample, cards: &Cards) -> Vec<Line> {
    let mut out = Vec::new();
    let procs: Vec<_> = s.procs.iter().filter(|p| !p.kernel).collect();

    out.push(match procs.len() {
        0 => line("processes", Said::Missing, "/proc lists none"),
        n => line(
            "processes",
            Said::Measured,
            format!("{n}, kernel threads aside"),
        ),
    });
    out.push(match s.memory_total {
        0 => line("memory", Said::Missing, "/proc/meminfo has no MemTotal"),
        _ => line("memory", Said::Measured, "/proc/meminfo"),
    });

    let things = [s.pressure.cpu, s.pressure.memory, s.pressure.io];
    out.push(match things.iter().filter(|w| w.is_some()).count() {
        3 => line("waiting", Said::Measured, "/proc/pressure"),
        0 => line(
            "waiting",
            Said::Missing,
            "the kernel does not measure pressure: psi=1 on its command line turns it on",
        ),
        _ => line(
            "waiting",
            Said::Partly,
            "/proc/pressure has some of cpu, memory and io",
        ),
    });

    let (said, n) = share(
        procs.iter().filter(|p| p.waited.is_some()).count(),
        procs.len(),
    );
    out.push(line(
        "waiting by process",
        said,
        format!("{n} processes, from schedstat"),
    ));
    let (said, n) = share(
        procs.iter().filter(|p| p.swap.is_some()).count(),
        procs.len(),
    );
    out.push(line(
        "swap by process",
        said,
        format!("{n} processes, from status"),
    ));
    let (said, n) = share(
        procs.iter().filter(|p| p.disk.is_some()).count(),
        procs.len(),
    );
    let why = match said {
        Said::Partly => format!("{n} processes: the rest are somebody else's, and hide it"),
        _ => format!("{n} processes"),
    };
    out.push(line("disk by process", said, why));

    // A machine still on cgroup v1 puts its processes in no v2 group.
    let grouped = procs.iter().filter(|p| !p.unit.is_empty()).count();
    if grouped == 0 {
        out.push(line(
            "control groups",
            Said::Missing,
            "no process is in a v2 control group: apps need cgroup v2",
        ));
    } else {
        let units = s.units.values();
        let all = s.units.len();
        out.push(line(
            "control groups",
            Said::Measured,
            format!("{all}, cgroup v2"),
        ));
        let count = |f: fn(&crate::collect::Unit) -> bool| units.clone().filter(|u| f(u)).count();
        // The root group has none of these files, and a group without the
        // controller has none of its own.
        let groups = |said: Said, n: String, file: &str| match said {
            Said::Measured => format!("{n} groups"),
            _ => format!("{n} groups: the rest have no {file}"),
        };
        let (said, n) = share(count(|u| u.pressure.cpu.is_some()), all);
        out.push(line(
            "waiting by group",
            said,
            groups(said, n, "cpu.pressure"),
        ));
        let (said, n) = share(count(|u| u.disk.is_some()), all);
        out.push(line("disk by group", said, groups(said, n, "io.stat")));
        let (said, n) = share(count(|u| u.killed.is_some()), all);
        out.push(line(
            "killed for memory",
            said,
            groups(said, n, "memory.events"),
        ));
    }
    if s.killed.is_none() {
        out.push(line(
            "killed, machine",
            Said::Missing,
            "/proc/vmstat has no oom_kill: the kernel is older than 4.13",
        ));
    }

    let h = &s.heat;
    out.push(match (h.cpu, h.cpu_limit) {
        (Some(_), Some(_)) => line(
            "CPU temperature",
            Said::Measured,
            "with its limit, /sys/class/hwmon",
        ),
        (Some(_), None) => line(
            "CPU temperature",
            Said::Measured,
            "no limit given, so it is never said to be near it",
        ),
        (None, _) => line(
            "CPU temperature",
            Said::None,
            "no sensor for the processor in /sys/class/hwmon: a virtual machine, or no driver",
        ),
    });
    out.push(match h.mhz {
        Some(_) => line(
            "CPU speed",
            Said::Measured,
            "/sys/devices/system/cpu/*/cpufreq",
        ),
        None => line(
            "CPU speed",
            Said::None,
            "no cpufreq: a virtual machine, or no driver",
        ),
    });
    out.push(match h.throttled() {
        Some(_) => line(
            "slowed for heat",
            Said::Measured,
            "/sys/devices/system/cpu/*/thermal_throttle",
        ),
        None => line(
            "slowed for heat",
            Said::None,
            "no thermal_throttle: not an Intel processor, or a virtual machine",
        ),
    });
    out.push(match h.fans.len() {
        0 => line(
            "fans",
            Said::None,
            "none in /sys/class/hwmon: no fan, or no driver for the board's",
        ),
        n => line("fans", Said::Measured, format!("{n} in /sys/class/hwmon")),
    });
    out.push(match h.disks.len() {
        0 => line(
            "disk temperature",
            Said::None,
            "no drive says: NVMe drives do, SATA ones with the drivetemp module",
        ),
        n => line("disk temperature", Said::Measured, format!("{n} drives")),
    });

    out.push(match &h.battery {
        None => line("battery", Said::None, "none in /sys/class/power_supply"),
        Some(b) if b.watts.is_none() && b.draining => line(
            "battery",
            Said::Missing,
            "it says neither power_now nor current_now and voltage_now",
        ),
        Some(b) if b.draining => line("battery", Said::Measured, "draw, while on it"),
        Some(_) => line(
            "battery",
            Said::Measured,
            "on mains now: its draw is said once it is not",
        ),
    });

    out.push(match &cards.nvidia {
        Ok(0) => line("NVIDIA cards", Said::None, "its library sees none"),
        Ok(n) => line("NVIDIA cards", Said::Measured, format!("{n}")),
        Err(e) => line(
            "NVIDIA cards",
            Said::None,
            format!("no library to ask: {e}"),
        ),
    });
    out.push(match cards.amd {
        0 => line("AMD cards", Said::None, "none in /sys/class/drm"),
        n => line(
            "AMD cards",
            Said::Measured,
            format!("{n}: only your own programs on them"),
        ),
    });
    out
}

/// The lines as text, and whether anything that could be measured was not.
pub fn report(lines: &[Line]) -> (String, bool) {
    let wide = lines.iter().map(|l| l.what.len()).max().unwrap_or(0);
    let mut text = String::new();
    for l in lines {
        text += &format!("{:<9}  {:<wide$}  {}\n", l.said.word(), l.what, l.why);
    }
    let missing = lines.iter().any(|l| l.said == Said::Missing);
    (text, !missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::tests::{proc, sample};
    use crate::collect::{Pressure, Unit, Wait};
    use std::time::Instant;

    fn said(lines: &[Line], what: &str) -> Said {
        let found = lines.iter().find(|l| l.what == what);
        found.unwrap_or_else(|| panic!("no {what}")).said
    }

    #[test]
    fn what_was_not_measured_is_said_and_why() {
        let mut theirs = proc(2, 1, &["db"]);
        theirs.disk = None;
        let mut s = sample(Instant::now(), vec![proc(1, 0, &["term"]), theirs]);
        s.memory_total = 1 << 30;
        s.units.insert(
            crate::apps::tests::TERM.into(),
            Unit {
                disk: Some(0),
                ..Unit::default()
            },
        );
        let cards = Cards {
            nvidia: Err("libnvidia-ml.so: not found".into()),
            amd: 0,
        };
        let lines = lines(&s, &cards);
        assert_eq!(said(&lines, "waiting"), Said::Missing);
        assert_eq!(said(&lines, "disk by process"), Said::Partly);
        assert_eq!(said(&lines, "disk by group"), Said::Measured);
        assert_eq!(said(&lines, "waiting by group"), Said::Missing);
        assert_eq!(said(&lines, "NVIDIA cards"), Said::None);
        let (text, fine) = report(&lines);
        assert!(!fine);
        assert!(text.contains("psi=1"), "{text}");
        assert!(text.contains("none here  NVIDIA cards"), "{text}");
        // Nothing in it is a process's own.
        assert!(!text.contains("term") && !text.contains("db"), "{text}");

        let w = Some(Wait::default());
        s.pressure = Pressure {
            cpu: w,
            memory: w,
            io: w,
        };
        s.killed = Some(0);
        for u in s.units.values_mut() {
            (u.pressure, u.killed) = (s.pressure, Some(0));
        }
        s.procs
            .iter_mut()
            .for_each(|p| (p.waited, p.swap) = (Some(0), Some(0)));
        assert!(report(&super::lines(&s, &cards)).1);
    }

    #[test]
    fn a_machine_on_cgroup_v1_says_so() {
        let mut p = proc(1, 0, &["init"]);
        p.unit = String::new();
        let s = sample(Instant::now(), vec![p]);
        let cards = Cards {
            nvidia: Ok(0),
            amd: 0,
        };
        let lines = lines(&s, &cards);
        assert_eq!(said(&lines, "control groups"), Said::Missing);
        assert!(lines.iter().all(|l| l.what != "disk by group"));
    }

    /// Whatever the machine the tests run on, every line has a word.
    #[test]
    fn it_reads_the_machine_it_is_on() {
        let s = crate::collect::Machine::this().sample();
        let cards = Cards {
            nvidia: Ok(0),
            amd: 0,
        };
        let (text, _) = report(&lines(&s, &cards));
        assert!(text.starts_with("measured   processes"), "{text}");
    }
}

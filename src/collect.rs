//! What the kernel says about this machine, read without root.
//!
//! Nothing here draws or knows that a terminal exists, so something other than
//! this TUI can read a machine through it.
//!
//! One rule: a number that could not be read is `None`, never zero. A process
//! whose disk use is hidden from us and one that does no I/O are different
//! facts.

use procfs_core::process::{Schedstat, Stat};
use procfs_core::FromRead;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Waiting, as the kernel measures it: the percent of the last 10, 60 and 300
/// seconds in which at least one task could not go on for want of something.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wait {
    pub s10: f32,
    pub s60: f32,
    pub s300: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pressure {
    pub cpu: Option<Wait>,
    pub memory: Option<Wait>,
    pub io: Option<Wait>,
}

/// A process, for as long as it lives: its pid and when it started. The pid
/// alone is reused.
pub type Id = (i32, u64);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proc {
    pub id: Id,
    pub ppid: i32,
    /// The kernel's name for it: at most 15 bytes, and what it calls itself.
    pub comm: String,
    pub args: Vec<String>,
    /// `pts/3`, for a process with a terminal.
    pub tty: Option<String>,
    pub cwd: Option<PathBuf>,
    /// The control group, as a path under `/sys/fs/cgroup`.
    pub unit: String,
    pub kernel: bool,
    /// CPU time used, in clock ticks.
    pub ticks: u64,
    /// Nanoseconds its threads were ready to run and had no CPU. All of them:
    /// `/proc/<pid>/schedstat` is the main thread's alone.
    pub waited: Option<u64>,
    /// Bytes of memory of its own, without what it shares.
    pub memory: u64,
    /// Bytes read from and written to disks. Only for our own processes.
    pub disk: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct Unit {
    pub pressure: Pressure,
    /// Bytes read from and written to disks by everything in it.
    pub disk: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Sample {
    pub at: Instant,
    pub host: String,
    pub cpus: usize,
    /// Ticks the machine has been busy and has had, over every CPU.
    pub busy: u64,
    pub ticks: u64,
    pub memory_total: u64,
    pub memory_available: u64,
    pub pressure: Pressure,
    pub procs: Vec<Proc>,
    /// Filled in by whoever reads the cards: see `gpu::Cards`.
    pub gpus: Vec<crate::gpu::Gpu>,
    pub units: HashMap<String, Unit>,
}

/// Where to read from. The real machine, or a folder made to look like one.
#[derive(Debug, Clone)]
pub struct Machine {
    proc: PathBuf,
    cgroup: PathBuf,
    page: u64,
    /// Clock ticks in a second.
    pub hz: u64,
}

impl Machine {
    pub fn this() -> Self {
        Self::at(Path::new("/proc"), Path::new("/sys/fs/cgroup"))
    }

    pub fn at(proc: &Path, cgroup: &Path) -> Self {
        let conf = |name, or| match unsafe { libc::sysconf(name) } {
            n if n > 0 => n as u64,
            _ => or,
        };
        Self {
            proc: proc.into(),
            cgroup: cgroup.into(),
            page: conf(libc::_SC_PAGESIZE, 4096),
            hz: conf(libc::_SC_CLK_TCK, 100),
        }
    }

    pub fn sample(&self) -> Sample {
        let at = Instant::now();
        let stat = text(&self.proc.join("stat"));
        let (busy, ticks) = cpu_line(&stat);
        let meminfo = text(&self.proc.join("meminfo"));
        let procs = self.procs();
        let mut units = HashMap::new();
        for p in procs.iter().filter(|p| !p.kernel) {
            if !units.contains_key(&p.unit) {
                units.insert(p.unit.clone(), self.unit(&p.unit));
            }
        }
        let cpu = |l: &&str| l.starts_with("cpu") && !l.starts_with("cpu ");
        Sample {
            at,
            host: printable(text(&self.proc.join("sys/kernel/hostname")).trim()),
            cpus: stat.lines().filter(cpu).count().max(1),
            busy,
            ticks,
            memory_total: line_number(&meminfo, "MemTotal:") * 1024,
            memory_available: line_number(&meminfo, "MemAvailable:") * 1024,
            pressure: pressure(&self.proc.join("pressure"), ""),
            procs,
            gpus: Vec::new(),
            units,
        }
    }

    fn unit(&self, path: &str) -> Unit {
        let dir = self.cgroup.join(path.trim_start_matches('/'));
        Unit {
            pressure: pressure(&dir, ".pressure"),
            disk: fs::read_to_string(dir.join("io.stat"))
                .ok()
                .map(|t| io_stat(&t)),
        }
    }

    fn procs(&self) -> Vec<Proc> {
        let Ok(dir) = fs::read_dir(&self.proc) else {
            return Vec::new();
        };
        let pid = |n: &str| n.bytes().all(|b| b.is_ascii_digit());
        dir.flatten()
            .filter(|e| e.file_name().to_str().is_some_and(pid))
            // One that ended since the folder was listed is simply not there.
            .filter_map(|e| self.proc(&e.path()))
            .collect()
    }

    fn proc(&self, dir: &Path) -> Option<Proc> {
        let stat = Stat::from_file(dir.join("stat")).ok()?;
        let mut p = Proc {
            id: (stat.pid, stat.starttime),
            ppid: stat.ppid,
            comm: printable(&stat.comm),
            tty: tty(stat.tty_nr),
            // kthreadd and its children: no memory, folder or command line.
            kernel: stat.pid == 2 || stat.ppid == 2,
            ticks: stat.utime + stat.stime,
            ..Proc::default()
        };
        if p.kernel {
            return Some(p);
        }
        p.args = fs::read(dir.join("cmdline"))
            .map(|raw| args(&raw))
            .unwrap_or_default();
        p.cwd = fs::read_link(dir.join("cwd")).ok();
        p.unit = cgroup(&text(&dir.join("cgroup")));
        p.memory = own_pages(&text(&dir.join("statm"))) * self.page;
        p.waited = waited(&dir.join("task"));
        p.disk = fs::read_to_string(dir.join("io"))
            .ok()
            .map(|t| line_number(&t, "read_bytes:") + line_number(&t, "write_bytes:"));
        Some(p)
    }
}

fn text(path: &Path) -> String {
    fs::read(path)
        .map(|raw| String::from_utf8_lossy(&raw).into_owned())
        .unwrap_or_default()
}

/// Text with nothing in it that a terminal would act on. A process chooses its
/// own name and command line.
fn printable(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn args(raw: &[u8]) -> Vec<String> {
    let raw = String::from_utf8_lossy(raw);
    let raw = raw.trim_end_matches('\0');
    if raw.is_empty() {
        return Vec::new();
    }
    raw.split('\0').map(printable).collect()
}

fn pressure(dir: &Path, ext: &str) -> Pressure {
    let read = |what: &str| wait(&dir.join(format!("{what}{ext}")));
    Pressure {
        cpu: read("cpu"),
        memory: read("memory"),
        io: read("io"),
    }
}

/// `None` where the kernel does not measure it: RHEL keeps the file and refuses
/// to read it until `psi=1` is on the kernel's command line.
fn wait(path: &Path) -> Option<Wait> {
    let text = fs::read_to_string(path).ok()?;
    let some = text.lines().find(|l| l.starts_with("some "))?;
    let over = |key: &str| {
        some.split(' ')
            .find_map(|w| w.strip_prefix(key)?.parse().ok())
    };
    Some(Wait {
        s10: over("avg10=")?,
        s60: over("avg60=")?,
        s300: over("avg300=")?,
    })
}

fn waited(tasks: &Path) -> Option<u64> {
    let mut sum = None;
    for task in fs::read_dir(tasks).ok()?.flatten() {
        if let Ok(s) = Schedstat::from_file(task.path().join("schedstat")) {
            *sum.get_or_insert(0) += s.run_delay;
        }
    }
    sum
}

/// The busy and the total ticks of `/proc/stat`'s first line. Waiting for a
/// disk is idle time, and `guest` is already counted in `user`.
fn cpu_line(stat: &str) -> (u64, u64) {
    let line = stat.lines().next().unwrap_or_default();
    let n: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .take(8)
        .filter_map(|n| n.parse().ok())
        .collect();
    let total: u64 = n.iter().sum();
    let idle = n.get(3).unwrap_or(&0) + n.get(4).unwrap_or(&0);
    (total - idle, total)
}

fn line_number(text: &str, key: &str) -> u64 {
    text.lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Pages resident and not shared. Adding up whole resident sizes counts a
/// browser's libraries once for each of its processes.
fn own_pages(statm: &str) -> u64 {
    let n: Vec<u64> = statm
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    let at = |i: usize| n.get(i).copied().unwrap_or(0);
    at(1).saturating_sub(at(2))
}

/// The v2 line. A machine still on v1 has none, and its processes no unit.
fn cgroup(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("0::"))
        .unwrap_or_default()
        .into()
}

fn io_stat(text: &str) -> u64 {
    text.split_whitespace()
        .filter_map(|w| {
            w.strip_prefix("rbytes=")
                .or_else(|| w.strip_prefix("wbytes="))
        })
        .filter_map(|n| n.parse::<u64>().ok())
        .sum()
}

fn tty(nr: i32) -> Option<String> {
    let nr = nr as u32;
    let (major, minor) = ((nr >> 8) & 0xfff, (nr & 0xff) | ((nr >> 12) & 0xfff00));
    match major {
        136..=143 => Some(format!("pts/{}", (major - 136) * 256 + minor)),
        4 => Some(format!("tty{minor}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_is_named_as_ps_names_it() {
        assert_eq!(tty(0), None);
        assert_eq!(tty(34816 + 3).as_deref(), Some("pts/3"));
        assert_eq!(tty(1025).as_deref(), Some("tty1"));
    }

    #[test]
    fn waiting_for_a_disk_is_not_being_busy() {
        assert_eq!(cpu_line("cpu  10 0 5 80 5 0 0 0 10 0\ncpu0 1"), (15, 100));
        assert_eq!(cpu_line(""), (0, 0));
    }

    #[test]
    fn memory_leaves_out_what_is_shared() {
        assert_eq!(own_pages("5000 300 100 1 0 200 0"), 200);
        assert_eq!(own_pages(""), 0);
    }

    #[test]
    fn disk_use_is_every_device_both_ways() {
        let t = "259:0 rbytes=10 wbytes=5 rios=1 wios=1 dbytes=9 dios=0\n8:0 rbytes=1 wbytes=0\n";
        assert_eq!(io_stat(t), 16);
    }

    #[test]
    fn a_command_line_cannot_carry_an_escape() {
        assert_eq!(args(b"a\0b\x1b[2Jc\n\0\0"), ["a", "b [2Jc "]);
        assert!(args(b"").is_empty());
    }

    #[test]
    fn what_is_not_measured_is_not_zero() {
        let nowhere = Machine::at(Path::new("/nonexistent"), Path::new("/nonexistent"));
        let s = nowhere.sample();
        assert_eq!(s.pressure, Pressure::default());
        assert_eq!(s.pressure.cpu, None);
        assert!(s.procs.is_empty());
        assert_eq!(nowhere.unit("/x.scope").disk, None);
    }

    /// This process, on whatever machine the tests run on.
    #[test]
    fn it_reads_the_machine_it_is_on() {
        let s = Machine::this().sample();
        let me = std::process::id() as i32;
        let me = s.procs.iter().find(|p| p.id.0 == me).expect("not listed");
        assert!(!me.args.is_empty());
        assert!(me.memory > 0 && me.cwd.is_some());
        assert!(s.cpus > 0 && s.ticks >= s.busy && s.memory_total > s.memory_available);
    }
}

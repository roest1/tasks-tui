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
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
    /// `R`, `S`, `D` and so on, as `ps` shows it. `D` is inside the kernel,
    /// waiting on a disk or a driver, and deaf to signals until it comes out.
    pub state: char,
    /// How long it has been in `D` without using any CPU, as far as samples
    /// show. `None` when it is not. See `Sample::follow`.
    pub still: Option<Duration>,
    /// From -20 to 19: the higher, the less it gets when the CPUs are wanted.
    pub nice: i64,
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
    /// Bytes of it the kernel moved out to swap to make room.
    pub swap: Option<u64>,
    /// Bytes read from and written to disks. Only for our own processes.
    pub disk: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct Unit {
    pub pressure: Pressure,
    /// Bytes read from and written to disks by everything in it.
    pub disk: Option<u64>,
    /// The group above that `disk` was counted for, everything else in it
    /// included. `None` where it is this group's own.
    pub disk_from: Option<String>,
    /// Processes in it the kernel has ended for want of memory, since it was
    /// made.
    pub killed: Option<u64>,
    /// Whether the whole scope or service it is in gives way to every other
    /// one. `None` where that cannot be said or set: no cpu controller, or a
    /// weight somebody chose, which undoing ours would lose.
    pub lowered: Option<bool>,
}

/// The scope or service a control group is in, as a path: an app may make
/// groups of its own below it. `user@1000.service` only holds the user's systemd.
pub fn whole(unit: &str) -> Option<&str> {
    let mut end = 0;
    for part in unit.split('/') {
        end += part.len();
        if (part.ends_with(".scope") || part.ends_with(".service")) && !part.starts_with("user@") {
            return Some(&unit[..end]);
        }
        end += 1;
    }
    None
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
    /// `None` on a machine with no swap.
    pub swap_total: Option<u64>,
    pub swap_free: u64,
    pub pressure: Pressure,
    /// Processes the kernel has ended for want of memory since it started.
    pub killed: Option<u64>,
    pub procs: Vec<Proc>,
    pub heat: crate::heat::Heat,
    /// Filled in by whoever reads the cards: see `gpu::Cards`.
    pub gpus: Vec<crate::gpu::Gpu>,
    pub units: HashMap<String, Unit>,
}

/// How long inside the kernel without a tick of CPU is stuck. A disk at work
/// keeps the process it works for in `D` at most samples (84% of them, for a
/// `dd` that was reading an NVMe drive at full speed on 2026-12-21), so being
/// there twice running says nothing. That process also uses CPU, and this is
/// long enough for even a slow drive to have answered.
const STUCK: Duration = Duration::from_secs(10);

impl Proc {
    /// Inside the kernel for so long, doing nothing, that it may never come out.
    pub fn stuck(&self) -> bool {
        self.still.is_some_and(|t| t >= STUCK)
    }
}

impl Sample {
    /// Works out what takes the sample before this one to know: `Proc::still`.
    pub fn follow(&mut self, last: Option<&Sample>) {
        let before: HashMap<Id, &Proc> = last
            .map(|s| s.procs.iter().map(|p| (p.id, p)).collect())
            .unwrap_or_default();
        for p in self.procs.iter_mut().filter(|p| p.state == 'D') {
            let was = before.get(&p.id).filter(|w| w.ticks == p.ticks);
            let was = last.zip(was.and_then(|w| w.still));
            p.still = match was {
                Some((last, still)) => Some(still + self.at.duration_since(last.at)),
                None => p.still.or(Some(Duration::ZERO)),
            };
        }
    }
}

/// Where to read from. The real machine, or a folder made to look like one.
#[derive(Debug, Clone)]
pub struct Machine {
    proc: PathBuf,
    cgroup: PathBuf,
    /// Beside `proc`: `/sys` for `/proc`.
    sys: PathBuf,
    page: u64,
    /// Clock ticks in a second.
    pub hz: u64,
    /// The fans, and when they were last asked.
    fans: RefCell<Option<(Instant, Vec<crate::heat::Fan>)>>,
}

/// How long the speed of the fans is kept. Asking three through a Dell's
/// firmware took 26 ms (2026-12-29), a third of a whole reading, and a fan takes
/// seconds to change its speed.
const FANS: Duration = Duration::from_secs(10);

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
            sys: proc.parent().unwrap_or(Path::new("/")).join("sys"),
            page: conf(libc::_SC_PAGESIZE, 4096),
            hz: conf(libc::_SC_CLK_TCK, 100),
            fans: RefCell::new(None),
        }
    }

    pub fn sample(&self) -> Sample {
        let at = Instant::now();
        let stat = text(&self.proc.join("stat"));
        let (busy, ticks) = cpu_line(&stat);
        let meminfo = text(&self.proc.join("meminfo"));
        let procs = self.procs();
        let mut units = HashMap::new();
        let twice = self.not_drives();
        for p in procs.iter().filter(|p| !p.kernel) {
            if !units.contains_key(&p.unit) {
                units.insert(p.unit.clone(), self.unit(&p.unit, &twice));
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
            swap_total: Some(line_number(&meminfo, "SwapTotal:") * 1024).filter(|&n| n > 0),
            swap_free: line_number(&meminfo, "SwapFree:") * 1024,
            pressure: pressure(&self.proc.join("pressure"), ""),
            killed: count(&text(&self.proc.join("vmstat")), "oom_kill"),
            procs,
            heat: crate::heat::Heat {
                fans: self.fans(at),
                ..crate::heat::read(&self.sys)
            },
            gpus: Vec::new(),
            units,
        }
    }

    fn fans(&self, now: Instant) -> Vec<crate::heat::Fan> {
        let mut kept = self.fans.borrow_mut();
        match &*kept {
            Some((at, fans)) if now.duration_since(*at) < FANS => fans.clone(),
            _ => {
                let fans = crate::heat::fans(&self.sys);
                *kept = Some((now, fans.clone()));
                fans
            }
        }
    }

    /// Block devices, as `MAJOR:MINOR`, whose traffic is no drive's or is
    /// counted again on the drive below: memory compressed in place of a swap
    /// disk (zram), a file mounted as a disk (loop), and whatever is stacked on
    /// other devices (encryption, LVM, RAID).
    fn not_drives(&self) -> HashSet<String> {
        let Ok(dir) = fs::read_dir(self.sys.join("dev/block")) else {
            return HashSet::new();
        };
        let above_another = |e: &fs::DirEntry| {
            let name = fs::read_link(e.path()).ok();
            let name = name.as_deref().and_then(Path::file_name);
            let name = name.unwrap_or_default().to_string_lossy();
            let below = fs::read_dir(e.path().join("slaves"));
            name.starts_with("zram")
                || name.starts_with("loop")
                || below.is_ok_and(|mut d| d.next().is_some())
        };
        dir.flatten()
            .filter(above_another)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// The disk count of a group, or of the nearest one above it in the same
    /// scope or service, and which that was. The kernel counts for a group only
    /// where the one above it has the io controller on, and a service that
    /// makes groups of its own often leaves it off in them.
    fn disk(&self, path: &str, twice: &HashSet<String>) -> (Option<u64>, Option<String>) {
        let mut at = path;
        loop {
            let dir = self.cgroup.join(at.trim_start_matches('/'));
            if let Ok(t) = fs::read_to_string(dir.join("io.stat")) {
                return (
                    Some(io_stat(&t, twice)),
                    (at != path).then(|| at.to_string()),
                );
            }
            let (up, name) = at.rsplit_once('/').unwrap_or_default();
            let whole = [".scope", ".service", ".slice"];
            if up.is_empty() || whole.iter().any(|w| name.ends_with(w)) {
                return (None, None);
            }
            at = up;
        }
    }

    fn lowered(&self, path: &str) -> Option<bool> {
        let dir = self.cgroup.join(path.trim_start_matches('/'));
        let idle = text(&dir.join("cpu.idle"));
        let weight = text(&dir.join("cpu.weight"));
        match (idle.trim(), weight.trim()) {
            ("1", _) => Some(true),
            ("0", "100") => Some(false),
            _ => None,
        }
    }

    fn unit(&self, path: &str, twice: &HashSet<String>) -> Unit {
        let dir = self.cgroup.join(path.trim_start_matches('/'));
        let (disk, disk_from) = self.disk(path, twice);
        Unit {
            pressure: pressure(&dir, ".pressure"),
            disk,
            disk_from,
            killed: count(&text(&dir.join("memory.events")), "oom_kill"),
            lowered: whole(path).and_then(|w| self.lowered(w)),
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
            state: stat.state,
            nice: stat.nice,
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
        p.swap = kb(&text(&dir.join("status")), "VmSwap:");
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

/// A `status` line such as `VmSwap:  1024 kB`, in bytes.
fn kb(text: &str, key: &str) -> Option<u64> {
    let rest = text.lines().find_map(|l| l.strip_prefix(key))?;
    let n: u64 = rest.split_whitespace().next()?.parse().ok()?;
    Some(n * 1024)
}

/// The number after `key` and a space, on a line of its own. `None` where the
/// line is not there: an old kernel, or no memory controller.
fn count(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(' '))
        .and_then(|n| n.trim().parse().ok())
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

/// Bytes both ways, over every device but those in `twice`.
fn io_stat(text: &str, twice: &HashSet<String>) -> u64 {
    text.lines()
        .filter(|l| !l.split(' ').next().is_some_and(|d| twice.contains(d)))
        .flat_map(str::split_whitespace)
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
        assert_eq!(io_stat(t, &HashSet::new()), 16);
        assert_eq!(io_stat(t, &HashSet::from(["8:0".into()])), 15);
    }

    /// Swap kept in memory is no disk, and a disk on a disk is one disk.
    #[test]
    fn what_is_no_drive_or_is_on_one_is_not_counted() {
        let root = std::env::temp_dir().join(format!("tasks-disks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let block = root.join("sys/dev/block");
        fs::create_dir_all(&block).unwrap();
        for (at, name, below) in [
            ("259:0", "nvme0n1", None),
            ("251:0", "zram0", None),
            ("7:0", "loop0", None),
            ("253:0", "dm-0", Some("nvme0n1p3")),
        ] {
            let device = root.join("sys/devices").join(name);
            fs::create_dir_all(device.join("slaves").join(below.unwrap_or_default())).unwrap();
            std::os::unix::fs::symlink(format!("../../devices/{name}"), block.join(at)).unwrap();
        }
        let m = Machine::at(&root.join("proc"), &root.join("cgroup"));
        let mut got: Vec<String> = m.not_drives().into_iter().collect();
        got.sort();
        assert_eq!(got, ["251:0", "253:0", "7:0"]);

        // A group of a service's own has no count, and the service has.
        let service = root.join("cgroup/system.slice/dev.service");
        fs::create_dir_all(service.join("inner")).unwrap();
        fs::write(service.join("io.stat"), "259:0 rbytes=7 wbytes=1\n").unwrap();
        let read = |at: &str| m.disk(at, &HashSet::new());
        let up = "/system.slice/dev.service";
        assert_eq!(read(&format!("{up}/inner")), (Some(8), Some(up.into())));
        assert_eq!(read(up), (Some(8), None));
        // Never the slice: that is everybody's.
        fs::write(root.join("cgroup/system.slice/io.stat"), "").unwrap();
        assert_eq!(read("/system.slice/other.service"), (None, None));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_group_is_in_the_first_scope_or_service_on_the_way_down() {
        let app = "/user.slice/user-1.slice/user@1.service/app.slice/app-x-1.scope";
        assert_eq!(whole(app), Some(app));
        assert_eq!(whole(&format!("{app}/inner/a.service")), Some(app));
        assert_eq!(whole("/user.slice/user-1.slice/user@1.service"), None);
        assert_eq!(whole("/"), None);
    }

    #[test]
    fn swap_is_read_in_bytes() {
        let status = "Name:\tx\nVmRSS:\t   900 kB\nVmSwap:\t    12 kB\n";
        assert_eq!(kb(status, "VmSwap:"), Some(12 * 1024));
        assert_eq!(kb("Name:\tx\n", "VmSwap:"), None);
    }

    #[test]
    fn a_count_is_the_line_of_its_own_name() {
        let events = "low 0\nhigh 3\nmax 1\noom 2\noom_kill 1\noom_group_kill 0\n";
        assert_eq!(count(events, "oom_kill"), Some(1));
        assert_eq!(count(events, "oom"), Some(2));
        assert_eq!(count("oom_kill_x 4\n", "oom_kill"), None);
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
        let unit = nowhere.unit("/x.scope", &HashSet::new());
        assert_eq!((unit.disk, unit.killed), (None, None));
        assert_eq!(s.killed, None);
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

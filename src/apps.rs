//! Processes, as the programs somebody started and the apps they run in.
//!
//! Where a process was started is the row ABOVE it, never the whole answer. A
//! terminal is one app to the kernel, so a list by app alone says "WezTerm" for
//! a build, an editor and a Python script. So: an app, the programs inside it,
//! and the processes of each.

use crate::collect::{whole, Id, Proc, Sample, Unit};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// What something used between two samples. Percents are of one CPU, as `top`
/// counts them, so a program on four CPUs is at 400.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Use {
    pub cpu: f64,
    pub wait: Option<f64>,
    pub memory: u64,
    /// Bytes moved out to swap.
    pub swap: Option<u64>,
    /// Bytes a second.
    pub disk: Option<f64>,
    /// Percent of one card, so a program that fills two is at 200.
    pub gpu: Option<f64>,
    pub gpu_memory: Option<u64>,
    /// Processes that stay inside the kernel (`Proc::stuck`).
    pub stuck: u32,
    /// Processes stopped (`T`), by a pause or anything else.
    pub paused: u32,
}

impl Use {
    fn add(&mut self, other: &Use) {
        let sum = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
        self.cpu += other.cpu;
        self.wait = sum(self.wait, other.wait);
        self.memory += other.memory;
        self.swap = match (self.swap, other.swap) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        self.disk = sum(self.disk, other.disk);
        self.gpu = sum(self.gpu, other.gpu);
        self.gpu_memory = match (self.gpu_memory, other.gpu_memory) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        self.stuck += other.stuck;
        self.paused += other.paused;
    }
}

#[derive(Debug, Clone)]
pub struct Process {
    pub proc: Proc,
    pub used: Use,
    /// Steps below the program's first process.
    pub depth: u16,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub name: String,
    /// The folder it was started in, for one on a terminal.
    pub place: String,
    /// The terminal, when the name and the folder are not enough.
    pub tty: Option<String>,
    /// The process that gives it its name and its identity.
    pub main: Id,
    /// A shell with nothing running in it.
    pub idle_shell: bool,
    /// Outlived what started it.
    pub detached: bool,
    pub used: Use,
    /// Parents before children.
    pub processes: Vec<Process>,
}

impl Program {
    pub fn label(&self) -> String {
        // The terminal before the folder: a narrow column cuts the end off, and
        // where there is a terminal it is the part that tells two rows apart.
        let mut s = self.name.clone();
        if let Some(tty) = &self.tty {
            s += &format!(" {tty}");
        }
        if !self.place.is_empty() {
            s += &format!(" \u{b7} {}", self.place);
        }
        s
    }
}

#[derive(Debug, Clone)]
pub struct App {
    /// What tells it from every other app, and stays while it runs. The name is
    /// its launcher's, which another app's launcher can give too.
    pub id: String,
    pub name: String,
    pub used: Use,
    pub programs: Vec<Program>,
    pub units: Vec<String>,
}

/// Which row of the top level a control group belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Home {
    App(String),
    /// systemd services, each of which is one program.
    Services(&'static str),
    Kernel,
}

pub const SYSTEM: &str = "system services";
pub const DESKTOP: &str = "desktop services";
pub const KERNEL: &str = "kernel";

/// `names` turns an app's id into what its launcher calls it.
pub fn group(old: Option<&Sample>, new: &Sample, hz: u64, names: &mut Names) -> Vec<App> {
    let used = usage(old, new, hz);
    let mut homes: BTreeMap<Home, Vec<&Proc>> = BTreeMap::new();
    let browsers = browsers(&new.procs);
    for p in &new.procs {
        let home = if p.kernel {
            Home::Kernel
        } else if let Some(app) = made_itself(&p.unit).and_then(|pid| browsers.get(&pid)) {
            Home::App(app.clone())
        } else {
            home(&p.unit)
        };
        homes.entry(home).or_default().push(p);
    }
    let mut apps: Vec<App> = homes
        .into_iter()
        .map(|(home, procs)| {
            let mut programs = match &home {
                Home::App(_) => programs(&procs, &used),
                Home::Services(_) => services(&procs, &used),
                Home::Kernel => kernel(&procs, &used),
            };
            let mut units: Vec<String> = procs
                .iter()
                .filter(|p| !p.kernel)
                .map(|p| p.unit.clone())
                .collect();
            units.sort();
            units.dedup();
            // A control group tells its disk use to anyone, and a process only
            // to its owner. A service is one group, unless it made more and
            // they are counted as one: then no single one has the number.
            if let Home::Services(_) = home {
                for p in &mut programs {
                    let unit = &p.processes[0].proc.unit;
                    let from = counted_in(new, unit);
                    let sharing = units.iter().filter(|u| counted_in(new, u) == from);
                    if sharing.count() > 1 {
                        continue;
                    }
                    if let Some(rate) = disk_rate(old, new, unit) {
                        p.used.disk = Some(rate);
                    }
                }
            }
            let mut total = Use::default();
            programs.iter().for_each(|p| total.add(&p.used));
            total.disk = units_disk(old, new, &procs, &used);
            App {
                id: match &home {
                    Home::App(id) => id.clone(),
                    Home::Services(name) => (*name).into(),
                    Home::Kernel => KERNEL.into(),
                },
                name: match home {
                    Home::App(id) if id.starts_with(CHROMIUM) => match programs.first() {
                        Some(p) => format!("{} \u{b7} {id}", p.name),
                        None => id,
                    },
                    // A hash says nothing. What runs in it does, and the hash
                    // only tells two of them apart.
                    Home::App(id) if id.starts_with(CONTAINER) => match programs.first() {
                        Some(p) => format!("{} \u{b7} {}", p.name, &id[..id.len().min(16)]),
                        None => id,
                    },
                    Home::App(id) => match spawned(&id).zip(programs.first()) {
                        Some(((by, hash), p)) => format!("{} \u{b7} {by} {hash}", p.label()),
                        None => names.of(&id),
                    },
                    Home::Services(name) => name.into(),
                    Home::Kernel => KERNEL.into(),
                },
                used: total,
                programs,
                units,
            }
        })
        .collect();
    tell_apart(&mut apps);
    apps
}

/// The id too, for apps whose launchers give them one name: a browser from a
/// package and the same one from Flatpak.
fn tell_apart(apps: &mut [App]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for a in apps.iter() {
        *seen.entry(a.name.clone()).or_default() += 1;
    }
    // One known by its id alone has said it.
    let alike = |a: &&mut App| seen[&a.name] > 1 && a.name != a.id;
    for a in apps.iter_mut().filter(alike) {
        a.name = format!("{} \u{b7} {}", a.name, a.id);
    }
}

/// What each process used since `old`. One that started since then used all it
/// ever has; one already there when the first sample was taken is not known yet
/// and reads as nothing.
fn usage(old: Option<&Sample>, new: &Sample, hz: u64) -> HashMap<Id, Use> {
    let before: HashMap<Id, &Proc> = old
        .map(|s| s.procs.iter().map(|p| (p.id, p)).collect())
        .unwrap_or_default();
    let secs = old.map_or(0.0, |o| new.at.duration_since(o.at).as_secs_f64());
    let rate = |now: u64, was: Option<u64>, per: f64| {
        if secs > 0.0 {
            now.saturating_sub(was.unwrap_or(0)) as f64 / per / secs
        } else {
            0.0
        }
    };
    let gpu = on_cards(new);
    new.procs
        .iter()
        .map(|p| {
            let (gpu, gpu_memory) = gpu(p);
            let was = before.get(&p.id);
            let used = Use {
                cpu: rate(p.ticks, was.map(|w| w.ticks), hz as f64) * 100.0,
                // A thread that ended takes its share of the sum with it.
                wait: p
                    .waited
                    .map(|n| rate(n, was.and_then(|w| w.waited), 1e9) * 100.0),
                memory: p.memory,
                swap: p.swap,
                disk: p.disk.map(|n| rate(n, was.and_then(|w| w.disk), 1.0)),
                gpu,
                gpu_memory,
                stuck: p.stuck() as u32,
                paused: (p.state == 'T') as u32,
            };
            (p.id, used)
        })
        .collect()
}

/// A process's load and memory on the cards, over all of them.
fn on_cards(s: &Sample) -> impl Fn(&Proc) -> (Option<f64>, Option<u64>) + '_ {
    let mut by_pid: HashMap<i32, Vec<&crate::gpu::User>> = HashMap::new();
    for user in s.gpus.iter().flat_map(|g| &g.users) {
        by_pid.entry(user.pid).or_default().push(user);
    }
    let hidden = s.gpus.iter().any(|g| g.ours_only);
    move |p| match by_pid.get(&p.id.0) {
        _ if s.gpus.is_empty() || p.kernel => (None, None),
        // Not knowing one card's share is not knowing the sum.
        Some(users) => (
            users.iter().map(|u| u.load).sum(),
            users.iter().map(|u| u.memory).sum(),
        ),
        // Whether it is somebody else's shows in what else it hides.
        None if hidden && p.disk.is_none() => (None, None),
        None => (Some(0.0), Some(0)),
    }
}

/// Bytes a second through the disks, for a control group.
pub fn disk_rate(old: Option<&Sample>, new: &Sample, unit: &str) -> Option<f64> {
    let old = old?;
    let secs = new.at.duration_since(old.at).as_secs_f64();
    let of = |s: &Sample| s.units.get(unit).and_then(|u: &Unit| u.disk);
    // Two counts of different groups have no difference to speak of.
    (secs > 0.0 && counted_in(old, unit) == counted_in(new, unit)).then_some(())?;
    Some(of(new)?.saturating_sub(of(old)?) as f64 / secs)
}

/// The group a control group's disk use is counted in: itself, or one above.
fn counted_in<'a>(s: &'a Sample, unit: &'a str) -> &'a str {
    let from = s.units.get(unit).and_then(|u| u.disk_from.as_deref());
    from.unwrap_or(unit)
}

/// The sum over the control groups these are in, each counted once. A group
/// that does not say, or was not there at the last sample, goes by what its
/// processes say: leaving it out would put an app below a program inside it.
fn units_disk(
    old: Option<&Sample>,
    new: &Sample,
    procs: &[&Proc],
    used: &HashMap<Id, Use>,
) -> Option<f64> {
    let sum = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
    };
    let mut groups: BTreeMap<&str, (Option<f64>, Option<f64>)> = BTreeMap::new();
    for p in procs.iter().filter(|p| !p.kernel) {
        let group = groups.entry(counted_in(new, &p.unit)).or_default();
        group.0 = group.0.or_else(|| disk_rate(old, new, &p.unit));
        group.1 = sum(group.1, used[&p.id].disk);
    }
    groups
        .into_values()
        .fold(None, |all, g| sum(all, g.0.or(g.1)))
}

fn home(unit: &str) -> Home {
    // The first scope or service on the way down. An app may make groups of its
    // own below it. `user@1000.service` only holds the user's own systemd.
    let part = unit
        .split('/')
        .find(|p| (p.ends_with(".scope") || p.ends_with(".service")) && !p.starts_with("user@"));
    let Some(part) = part else {
        return Home::Services(SYSTEM);
    };
    let (stem, kind) = part.rsplit_once('.').unwrap_or((part, ""));
    if let Some(id) = app_id(stem, kind) {
        return Home::App(id);
    }
    let mine = unit.starts_with("/user.slice/") && unit.contains("/user@");
    match kind {
        "scope" if stem.starts_with("session-") => Home::App("login session".into()),
        "scope" if stem != "init" => Home::App(container(stem).unwrap_or(stem.into())),
        _ if mine => Home::Services(DESKTOP),
        _ => Home::Services(SYSTEM),
    }
}

/// An app nobody launched from a desktop, by the pid in its group's name.
const CHROMIUM: &str = "Chromium ";

/// The process that made this control group for itself, where it is one of
/// Chromium's. Every browser and app built on Chromium moves out of the group it
/// was launched in, into `app-org.chromium.Chromium-PID.scope` unless its maker
/// gave it an id: Brave does not (1.101, 2026-12-31).
fn made_itself(unit: &str) -> Option<i32> {
    let (_, scope) = whole(unit)?.rsplit_once('/')?;
    let pid = scope.strip_prefix("app-org.chromium.Chromium-")?;
    pid.strip_suffix(".scope")?.parse().ok()
}

/// The app each of those is, by the process that made it: what it was launched
/// as, or one of its own. By the group's name it would be one app with every
/// other browser and every headless one a test runs, and `x` would end them all.
fn browsers(procs: &[Proc]) -> HashMap<i32, String> {
    let made: HashSet<i32> = procs.iter().filter_map(|p| made_itself(&p.unit)).collect();
    if made.is_empty() {
        return HashMap::new();
    }
    // A desktop names a scope for the process it starts in it. That is the
    // browser, or a script that runs it. Any other program that runs one, as a
    // terminal can be told to, is an app that can be ended without it.
    let launched: HashMap<i32, String> = procs
        .iter()
        .filter(|p| made_itself(&p.unit).is_none())
        .filter_map(|p| {
            let (_, scope) = whole(&p.unit)?.rsplit_once('/')?;
            let stem = scope.strip_suffix(".scope")?;
            let pid = stem.rsplit_once('-')?.1.parse().ok()?;
            Some((pid, app_id(stem, "scope")?))
        })
        .collect();
    let parents: HashMap<i32, i32> = procs.iter().map(|p| (p.id.0, p.ppid)).collect();
    // By its command line: the kernel calls a script by its file's name.
    let scripts: HashSet<i32> = procs
        .iter()
        .filter(|p| p.args.first().is_some_and(|a| is_shell(base(a))))
        .map(|p| p.id.0)
        .collect();
    let app = |pid: i32| {
        let script = || launched.get(parents.get(&pid).filter(|p| scripts.contains(p))?);
        let known = launched.get(&pid).or_else(script).cloned();
        (pid, known.unwrap_or_else(|| format!("{CHROMIUM}{pid}")))
    };
    made.into_iter().map(app).collect()
}

/// The app's id in a name made by the rules a desktop follows:
/// `app[-launcher]-ID-RANDOM.scope` or `app[-launcher]-ID[@RANDOM].service`,
/// with any dash of the id's own written `\x2d`.
fn app_id(stem: &str, kind: &str) -> Option<String> {
    let rest = stem.strip_prefix("app-")?;
    let mut parts: Vec<&str> = match kind {
        "scope" => rest.rsplit_once('-')?.0,
        _ => rest.split('@').next()?,
    }
    .split('-')
    .collect();
    let id = parts.pop().filter(|id| !id.is_empty())?;
    Some(unescape(id))
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find("\\x") {
        out.push_str(&rest[..at]);
        let code = rest
            .get(at + 2..at + 4)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .filter(|b| (0x20..0x7f).contains(b));
        match code {
            Some(b) => {
                out.push(b as char);
                rest = &rest[at + 4..];
            }
            None => {
                out.push_str("\\x");
                rest = &rest[at + 2..];
            }
        }
    }
    out + rest
}

/// The terminal that made a scope for one pane or tab, and enough of the random
/// rest to tell two apart: `tmux-spawn-UUID`, `vte-spawn-UUID`. What runs there
/// is what a person knows it by.
fn spawned(id: &str) -> Option<(&str, &str)> {
    let (by, uuid) = id.split_once("-spawn-")?;
    let hex = |c: char| c.is_ascii_hexdigit() || c == '-';
    (uuid.len() == 36 && uuid.chars().all(hex)).then(|| (by, &uuid[..8]))
}

const CONTAINER: &str = "container ";

fn container(stem: &str) -> Option<String> {
    let runtimes = ["libpod-", "docker-", "cri-containerd-", "crio-"];
    let hash = runtimes.iter().find_map(|r| stem.strip_prefix(r))?;
    Some(format!("{CONTAINER}{}", hash.get(..12).unwrap_or(hash)))
}

/// One program for each service, named for it.
fn services(procs: &[&Proc], used: &HashMap<Id, Use>) -> Vec<Program> {
    let mut by_unit: BTreeMap<&str, Vec<&Proc>> = BTreeMap::new();
    for p in procs {
        by_unit.entry(&p.unit).or_default().push(p);
    }
    by_unit
        .into_iter()
        .map(|(unit, members)| {
            let tree = Tree::of(&members);
            let mut all = Vec::new();
            tree.roots.iter().for_each(|r| tree.below(r, 0, &mut all));
            let last = unit.rsplit('/').next().unwrap_or_default();
            let name = match last.strip_suffix(".service") {
                // `dbus-:1.2-org.example.Thing@0` and `org.example.Thing@user`
                // are addresses. What runs there has a shorter name.
                Some(stem) if !stem.starts_with("dbus-:") && stem.matches('.').count() < 2 => {
                    unescape(stem)
                }
                _ => name(all[0].0).0,
            };
            program(name, String::new(), all[0].0.id, &all, used)
        })
        .collect()
}

fn kernel(procs: &[&Proc], used: &HashMap<Id, Use>) -> Vec<Program> {
    procs
        .iter()
        .map(|p| program(p.comm.clone(), String::new(), p.id, &[(p, 0)], used))
        .collect()
}

fn program(
    name: String,
    place: String,
    main: Id,
    members: &[(&Proc, u16)],
    used: &HashMap<Id, Use>,
) -> Program {
    let mut total = Use::default();
    let processes = members
        .iter()
        .map(|&(p, depth)| {
            let used = used.get(&p.id).copied().unwrap_or_default();
            total.add(&used);
            Process {
                proc: p.clone(),
                used,
                depth,
            }
        })
        .collect();
    Program {
        name,
        place,
        tty: None,
        main,
        idle_shell: false,
        detached: false,
        used: total,
        processes,
    }
}

/// The processes of one app, by who started whom.
struct Tree<'a> {
    roots: Vec<&'a Proc>,
    children: HashMap<i32, Vec<&'a Proc>>,
}

impl<'a> Tree<'a> {
    fn of(procs: &[&'a Proc]) -> Self {
        let mut sorted = procs.to_vec();
        sorted.sort_by_key(|p| (p.id.1, p.id.0));
        let here: HashSet<i32> = sorted.iter().map(|p| p.id.0).collect();
        let mut tree = Self {
            roots: Vec::new(),
            children: HashMap::new(),
        };
        for p in sorted {
            if here.contains(&p.ppid) && p.ppid != p.id.0 {
                tree.children.entry(p.ppid).or_default().push(p);
            } else {
                tree.roots.push(p);
            }
        }
        tree
    }

    fn children(&self, p: &Proc) -> &[&'a Proc] {
        self.children.get(&p.id.0).map_or(&[], Vec::as_slice)
    }

    fn below(&self, p: &'a Proc, depth: u16, out: &mut Vec<(&'a Proc, u16)>) {
        out.push((p, depth));
        for c in self.children(p) {
            self.below(c, depth + 1, out);
        }
    }
}

/// The programs of an app.
///
/// A child is a program of its own when a person started it: the first process
/// on a terminal, or what a shell waiting at a prompt was told to run. Anything
/// else is its parent's helper.
fn programs(procs: &[&Proc], used: &HashMap<Id, Use>) -> Vec<Program> {
    let tree = Tree::of(procs);
    let mut out = Vec::new();
    let mut leaders: HashSet<&str> = HashSet::new();
    for root in &tree.roots {
        // The oldest in a group is what the launcher started. A later one lost
        // its parent.
        let detached = !leaders.insert(&root.unit);
        walk(&tree, root, Vec::new(), detached, used, &mut out);
    }
    distinguish(&mut out);
    out
}

/// `shells` are the prompts above `p`, folded into the first thing they run.
fn walk<'a>(
    tree: &Tree<'a>,
    p: &'a Proc,
    mut shells: Vec<(&'a Proc, u16)>,
    detached: bool,
    used: &HashMap<Id, Use>,
    out: &mut Vec<Program>,
) {
    let (label, kind) = name(p);
    if kind == Kind::Prompt {
        shells.push((p, shells.len() as u16));
        let kids = tree.children(p);
        if kids.is_empty() {
            let mut row = program(label, place(p), p.id, &shells, used);
            row.idle_shell = true;
            row.detached = detached;
            out.push(row);
        }
        for kid in kids {
            walk(tree, kid, std::mem::take(&mut shells), detached, used, out);
        }
        return;
    }
    let base = shells.len() as u16;
    let mut mine = shells;
    let mut own = Vec::new();
    helpers(tree, p, base, &mut mine, &mut own);
    let mut row = program(label, place(p), p.id, &mine, used);
    row.detached = detached;
    out.push(row);
    for kid in own {
        walk(tree, kid, Vec::new(), false, used, out);
    }
}

/// What a person comes in through. Like a prompt, it runs what it was told to,
/// and that is nobody's helper: a build started over ssh is not sshd's.
fn lets_in(p: &Proc) -> bool {
    let doors = ["sshd", "sshd-session", "tailscaled", "login"];
    doors.contains(&p.comm.as_str())
}

/// `p` and everything under it that is its own, with what is not left in `own`.
fn helpers<'a>(
    tree: &Tree<'a>,
    p: &'a Proc,
    depth: u16,
    mine: &mut Vec<(&'a Proc, u16)>,
    own: &mut Vec<&'a Proc>,
) {
    mine.push((p, depth));
    for kid in tree.children(p) {
        if lets_in(p) || (kid.tty.is_some() && kid.tty != p.tty) {
            own.push(kid);
        } else {
            helpers(tree, kid, depth + 1, mine, own);
        }
    }
}

/// The folder a program on a terminal was started in.
fn place(p: &Proc) -> String {
    let (Some(_), Some(cwd)) = (&p.tty, &p.cwd) else {
        return String::new();
    };
    if std::env::var_os("HOME").is_some_and(|h| Path::new(&h) == cwd) {
        return "~".into();
    }
    match cwd.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => "/".into(),
    }
}

/// The terminal too, for programs a name and a folder leave alike.
fn distinguish(programs: &mut [Program]) {
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for p in programs.iter() {
        *seen.entry((p.name.clone(), p.place.clone())).or_default() += 1;
    }
    for p in programs {
        if seen[&(p.name.clone(), p.place.clone())] > 1 {
            let main = p.processes.iter().find(|q| q.proc.id == p.main);
            p.tty = main.and_then(|m| m.proc.tty.clone());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A shell a person types at.
    Prompt,
    Other,
}

fn is_shell(name: &str) -> bool {
    matches!(name, "bash" | "zsh" | "fish" | "sh" | "dash" | "ksh")
}

/// What to call a process, and whether it is a shell's prompt.
pub fn name(p: &Proc) -> (String, Kind) {
    let arg0 = p.args.first().map(String::as_str).unwrap_or_default();
    let program = base(arg0).trim_start_matches('-');
    if is_shell(&p.comm) {
        return match script(&p.args[1.min(p.args.len())..], &[]) {
            Run::File(f) => (f, Kind::Other),
            Run::Code => (format!("{} -c", p.comm), Kind::Other),
            Run::Nothing if p.tty.is_some() => (p.comm.clone(), Kind::Prompt),
            Run::Nothing => (p.comm.clone(), Kind::Other),
        };
    }
    // The flags that take the next word, which is then not the script.
    let takes: Option<&[&str]> = if program.starts_with("python") {
        Some(&["-W", "-X", "--check-hash-based-pycs"])
    } else if matches!(program, "node" | "bun" | "deno") {
        Some(&["-r", "--require", "--import", "--loader", "-C", "--cwd"])
    } else if matches!(program, "perl" | "ruby") {
        Some(&["-I"])
    } else {
        None
    };
    // Only while it still calls itself that: a program can rename itself, and
    // one that did knows better.
    if let Some(takes) = takes.filter(|_| interprets(program, &p.comm)) {
        match script(&p.args[1..], takes) {
            Run::File(f) => return (f, Kind::Other),
            Run::Code => return (format!("{program} -c"), Kind::Other),
            Run::Nothing => return (program.into(), Kind::Other),
        }
    }
    // The kernel keeps 15 bytes of a name, and the command line has the rest.
    if p.comm.len() == 15 && program.starts_with(&p.comm) {
        return (program.into(), Kind::Other);
    }
    (p.comm.clone(), Kind::Other)
}

/// `python3` is started as a link to `python3.14`, and node's main thread
/// calls itself `MainThread`.
fn interprets(program: &str, comm: &str) -> bool {
    comm == "MainThread" || comm.starts_with(program) || program.starts_with(comm)
}

enum Run {
    File(String),
    /// Told what to do on the command line itself.
    Code,
    Nothing,
}

fn script(args: &[String], takes: &[&str]) -> Run {
    let mut args = args.iter().map(String::as_str);
    while let Some(a) = args.next() {
        match a {
            "-c" | "-e" | "-p" | "--eval" | "--print" => return Run::Code,
            // Shells take letters together: `bash -lc '…'`.
            _ if a.starts_with('-') && !a.starts_with("--") && a.ends_with('c') && a.len() < 5 => {
                return Run::Code
            }
            "-m" | "run" => {
                if let Some(next) = args.next() {
                    return Run::File(base(next).into());
                }
            }
            _ if takes.contains(&a) => {
                args.next();
            }
            _ if a.starts_with('-') || a.is_empty() => {}
            _ => return Run::File(script_name(a)),
        }
    }
    Run::Nothing
}

/// A file's name, with its folder's when the name alone says nothing.
fn script_name(path: &str) -> String {
    let file = base(path);
    let vague = matches!(
        file,
        "index.js" | "main.js" | "cli.js" | "index.mjs" | "cli.mjs" | "main.py" | "__main__.py"
    );
    let dir = Path::new(path).parent().and_then(|d| d.file_name());
    match dir.filter(|_| vague) {
        Some(d) => format!("{}/{file}", d.to_string_lossy()),
        None => file.into(),
    }
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What apps call themselves, from the files their launchers are made of.
#[derive(Default)]
pub struct Names {
    dirs: Vec<std::path::PathBuf>,
    known: HashMap<String, String>,
}

impl Names {
    pub fn of_this_machine() -> Self {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let mut dirs = Vec::new();
        if let Some(home) = home {
            dirs.push(home.join(".local/share/applications"));
            dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
        }
        for d in [
            "/usr/local/share/applications",
            "/usr/share/applications",
            "/var/lib/flatpak/exports/share/applications",
        ] {
            dirs.push(d.into());
        }
        Self::in_dirs(dirs)
    }

    pub fn in_dirs(dirs: Vec<std::path::PathBuf>) -> Self {
        Self {
            dirs,
            known: HashMap::new(),
        }
    }

    fn of(&mut self, id: &str) -> String {
        if let Some(name) = self.known.get(id) {
            return name.clone();
        }
        let name = self
            .dirs
            .iter()
            .filter_map(|d| std::fs::read_to_string(d.join(format!("{id}.desktop"))).ok())
            .find_map(|t| launcher_name(&t))
            .unwrap_or_else(|| short(id));
        self.known.insert(id.into(), name.clone());
        name
    }
}

/// `Name=` of the launcher itself, and not of one of its extra actions.
fn launcher_name(text: &str) -> Option<String> {
    text.lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix("Name="))
        .map(|n| n.trim().chars().filter(|c| !c.is_control()).collect())
        .filter(|n: &String| !n.is_empty())
}

/// `org.example.Reader` without a launcher to ask.
fn short(id: &str) -> String {
    match id.matches('.').count() {
        0 | 1 => id.into(),
        _ => id.rsplit('.').next().unwrap_or(id).into(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::collect::{Pressure, Sample};
    use std::time::{Duration, Instant};

    pub const TERM: &str =
        "/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-org.example.Term-100.scope";

    pub fn proc(pid: i32, ppid: i32, args: &[&str]) -> Proc {
        let comm = base(args[0]).trim_start_matches('-');
        Proc {
            id: (pid, pid as u64),
            ppid,
            comm: comm.chars().take(15).collect(),
            args: args.iter().map(|a| a.to_string()).collect(),
            unit: TERM.into(),
            disk: Some(0),
            ..Proc::default()
        }
    }

    pub fn on(mut p: Proc, tty: &str, cwd: &str) -> Proc {
        p.tty = Some(tty.into());
        p.cwd = Some(cwd.into());
        p
    }

    pub fn sample(at: Instant, procs: Vec<Proc>) -> Sample {
        Sample {
            at,
            host: "lighthouse".into(),
            cpus: 4,
            busy: 0,
            ticks: 0,
            memory_total: 0,
            memory_available: 0,
            swap_total: None,
            swap_free: 0,
            pressure: Pressure::default(),
            killed: None,
            units: HashMap::new(),
            heat: Default::default(),
            gpus: Vec::new(),
            procs,
        }
    }

    fn rows(procs: Vec<Proc>) -> Vec<String> {
        let s = sample(Instant::now(), procs);
        let apps = group(None, &s, 100, &mut Names::default());
        assert_eq!(apps.len(), 1, "{apps:?}");
        let show = |p: &Program| {
            let mark = if p.idle_shell { " idle" } else { "" };
            let gone = if p.detached { " detached" } else { "" };
            let n = p.processes.len();
            format!("{}|{n}{mark}{gone}", p.label())
        };
        apps[0].programs.iter().map(show).collect()
    }

    /// The list this was asked for: a terminal is not the answer to "what is
    /// running", only to where.
    #[test]
    fn a_terminal_opens_into_what_runs_in_it() {
        let got = rows(vec![
            proc(100, 1, &["/usr/bin/term-gui"]),
            proc(101, 100, &["term-helper"]),
            on(proc(110, 100, &["-bash"]), "pts/0", "/src/app"),
            on(proc(111, 110, &["github"]), "pts/0", "/src/app"),
            on(proc(120, 100, &["bash"]), "pts/1", "/src/ml"),
            on(
                proc(121, 120, &["python3", "-u", "lib/train.py", "--x"]),
                "pts/1",
                "/src/ml",
            ),
            on(proc(122, 121, &["python3", "lib/train.py"]), "pts/1", "/"),
            on(proc(130, 100, &["bash"]), "pts/2", "/src/app"),
        ]);
        assert_eq!(
            got,
            [
                "term-gui|2",
                "github \u{b7} app|2",
                "train.py \u{b7} ml|3",
                "bash \u{b7} app|1 idle"
            ]
        );
    }

    #[test]
    fn two_alike_are_told_apart_by_terminal() {
        let got = rows(vec![
            on(proc(110, 1, &["claude"]), "pts/0", "/src/app"),
            on(proc(120, 110, &["claude"]), "pts/1", "/src/app"),
            on(proc(130, 110, &["claude"]), "pts/2", "/src/other"),
        ]);
        assert_eq!(
            got,
            [
                "claude pts/0 \u{b7} app|1",
                "claude pts/1 \u{b7} app|1",
                "claude \u{b7} other|1"
            ]
        );
    }

    #[test]
    fn what_a_program_runs_for_itself_is_its_helper() {
        let got = rows(vec![
            on(proc(110, 1, &["bash"]), "pts/0", "/src"),
            on(proc(111, 110, &["claude"]), "pts/0", "/src"),
            proc(112, 111, &["bash", "-c", "make"]),
            proc(113, 112, &["make"]),
        ]);
        assert_eq!(got, ["claude \u{b7} src|4"]);
    }

    /// Found on a real machine, where an encoder was put down to the daemon.
    #[test]
    fn what_was_started_over_ssh_is_not_the_daemons() {
        let got = rows(vec![
            proc(100, 1, &["tailscaled", "be-child", "ssh"]),
            proc(110, 100, &["bash", "-c", "ffmpeg x"]),
            proc(111, 110, &["ffmpeg"]),
            on(proc(120, 100, &["-bash"]), "pts/0", "/src"),
            on(proc(121, 120, &["make"]), "pts/0", "/src"),
        ]);
        assert_eq!(got, ["tailscaled|1", "bash -c|2", "make \u{b7} src|2"]);
    }

    /// Two jobs under one prompt: the shell is counted once.
    #[test]
    fn a_shell_folds_into_the_first_of_its_jobs() {
        let got = rows(vec![
            on(proc(110, 1, &["bash"]), "pts/0", "/src"),
            on(proc(111, 110, &["make"]), "pts/0", "/src"),
            on(proc(112, 110, &["vim"]), "pts/0", "/src"),
        ]);
        assert_eq!(got, ["make \u{b7} src|2", "vim \u{b7} src|1"]);
    }

    #[test]
    fn one_that_lost_its_parent_stays_in_its_app() {
        let got = rows(vec![
            proc(100, 1, &["term-gui"]),
            proc(140, 1, &["wl-copy"]),
        ]);
        assert_eq!(got, ["term-gui|1", "wl-copy|1 detached"]);
    }

    #[test]
    fn a_script_is_named_and_not_what_runs_it() {
        let named = |args: &[&str]| name(&proc(1, 0, args)).0;
        assert_eq!(named(&["python3", "-X", "dev", "/a/train.py"]), "train.py");
        assert_eq!(named(&["python3", "-m", "http.server"]), "http.server");
        assert_eq!(named(&["python3", "-c", "x"]), "python3 -c");
        assert_eq!(named(&["python3"]), "python3");
        assert_eq!(named(&["node", "/x/vite/cli.js"]), "vite/cli.js");
        assert_eq!(named(&["bun", "run", "dev"]), "dev");
        assert_eq!(named(&["bash", "./deploy.sh", "now"]), "deploy.sh");
        assert_eq!(named(&["bash", "-lc", "x y"]), "bash -c");
        assert_eq!(
            named(&["/usr/libexec/gnome-calendar-service"]),
            "gnome-calendar-service"
        );
        let mut renamed = proc(1, 0, &["node", "/x/server.js"]);
        renamed.comm = "my-server".into();
        assert_eq!(name(&renamed).0, "my-server");
    }

    #[test]
    fn a_control_group_says_whose_it_is() {
        let user = "/user.slice/user-1000.slice/user@1000.service";
        let app = |id: &str| Home::App(id.into());
        for (unit, want) in [
            (TERM.to_string(), app("org.example.Term")),
            (
                format!("{user}/app.slice/app-slack-77.scope/sub"),
                app("slack"),
            ),
            (
                format!("{user}/app.slice/app-gnome-my\\x2dapp-9.scope"),
                app("my-app"),
            ),
            (
                format!("{user}/app.slice/app-org.example.Files@ab12.service"),
                app("org.example.Files"),
            ),
            (
                format!("{user}/session.slice/pipewire.service"),
                Home::Services(DESKTOP),
            ),
            (format!("{user}/init.scope"), Home::Services(DESKTOP)),
            ("/system.slice/sshd.service".into(), Home::Services(SYSTEM)),
            ("/init.scope".into(), Home::Services(SYSTEM)),
            (String::new(), Home::Services(SYSTEM)),
            (
                "/user.slice/user-1000.slice/session-3.scope".into(),
                app("login session"),
            ),
            (
                "/machine.slice/libpod-0123456789abcdef.scope".into(),
                app("container 0123456789ab"),
            ),
        ] {
            assert_eq!(home(&unit), want, "{unit}");
        }
    }

    #[test]
    fn an_app_goes_by_its_launchers_name() {
        let text =
            "[Desktop Entry]\nType=Application\nName=The Term\n[Desktop Action x]\nName=No\n";
        assert_eq!(launcher_name(text).as_deref(), Some("The Term"));
        assert_eq!(launcher_name("[Desktop Action x]\nName=No\n"), None);
        assert_eq!(short("org.example.Term"), "Term");
        assert_eq!(short("slack"), "slack");
    }

    /// A browser built on Chromium moves itself out of its launcher's group, into
    /// one called Chromium whatever the browser is.
    #[test]
    fn a_browser_is_the_app_that_was_launched() {
        let slice = "/user.slice/user-1000.slice/user@1000.service/app.slice";
        let at = |unit: &str, mut p: Proc| {
            p.unit = format!("{slice}/{unit}.scope");
            p
        };
        let own = |pid| format!("app-org.chromium.Chromium-{pid}");
        let web = "app-gnome-web\\x2dbrowser-300";
        let mail = "app-gnome-mail-500";
        let s = sample(
            Instant::now(),
            vec![
                // Its launcher runs a script, and that the browser.
                at(web, proc(300, 1, &["/bin/bash", "/usr/bin/web"])),
                at(web, proc(301, 300, &["cat"])),
                at(&own(307), proc(307, 300, &["web"])),
                at(&own(307), proc(310, 307, &["web", "--type=renderer"])),
                // Its launcher runs it, and what it had started by then stays.
                at(&own(500), proc(500, 1, &["mail"])),
                at(mail, proc(501, 500, &["mail", "--type=zygote"])),
                // No launcher: a terminal's test runs one, and it is not the
                // terminal, which can be ended without it.
                proc(100, 1, &["term"]),
                on(proc(110, 100, &["test"]), "pts/0", "/src"),
                at(&own(700), proc(700, 110, &["headless"])),
                at(&own(800), proc(800, 110, &["headless"])),
                // Nor is one the terminal itself was told to run.
                at("app-gnome-other-900", proc(900, 1, &["other"])),
                at(&own(910), proc(910, 900, &["headless"])),
            ],
        );
        let apps = group(None, &s, 100, &mut Names::default());
        let got: Vec<(&str, usize)> = apps
            .iter()
            .map(|a| (&*a.name, a.programs.iter().map(|p| p.processes.len()).sum()))
            .collect();
        assert_eq!(
            got,
            [
                ("headless \u{b7} Chromium 700", 1),
                ("headless \u{b7} Chromium 800", 1),
                ("headless \u{b7} Chromium 910", 1),
                ("mail", 2),
                ("Term", 2),
                ("other", 1),
                ("web-browser", 4),
            ]
        );
        let web = apps.iter().find(|a| a.name == "web-browser").unwrap();
        assert_eq!(web.programs.len(), 1, "the browser is its script's");
    }

    #[test]
    fn a_container_goes_by_what_runs_in_it() {
        let mut server = proc(50, 1, &["python3", "/app/serve.py"]);
        server.unit = "/kubepods.slice/x.slice/cri-containerd-0123456789abcdef.scope".into();
        let s = sample(Instant::now(), vec![server]);
        let apps = group(None, &s, 100, &mut Names::default());
        assert_eq!(apps[0].name, "serve.py \u{b7} container 012345");
    }

    /// tmux puts each pane in a scope of its own, and GNOME's terminals each tab.
    #[test]
    fn a_pane_goes_by_what_runs_in_it() {
        let slice = "/user.slice/user-1000.slice/user@1000.service";
        let pane = |scope: &str, p: Proc| {
            let mut p = on(p, "pts/0", "/src/app");
            p.unit = format!("{slice}/{scope}.scope");
            p
        };
        let tmux = "tmux-spawn-0a1b2c3d-1111-2222-3333-444455556666";
        let tab = "app.slice/vte-spawn-9f8e7d6c-1111-2222-3333-444455556666";
        let mut shell = pane(tab, proc(200, 1, &["bash"]));
        shell.cwd = Some("/src/web".into());
        let s = sample(
            Instant::now(),
            vec![
                pane(tmux, proc(100, 1, &["-bash"])),
                pane(tmux, proc(101, 100, &["make"])),
                shell,
            ],
        );
        let apps = group(None, &s, 100, &mut Names::default());
        let names: Vec<&str> = apps.iter().map(|a| &*a.name).collect();
        assert_eq!(
            names,
            [
                "make \u{b7} app \u{b7} tmux 0a1b2c3d",
                "bash \u{b7} web \u{b7} vte 9f8e7d6c"
            ]
        );
        assert_eq!(spawned("my-spawn-thing"), None);
    }

    #[test]
    fn a_program_on_two_cards_is_on_both() {
        use crate::gpu::{Gpu, User};
        let user = |pid, load, memory| User {
            pid,
            load,
            memory: Some(memory),
        };
        let card = |users, ours_only| Gpu {
            users,
            ours_only,
            ..Gpu::default()
        };
        let (mut train, mut x) = (proc(100, 1, &["train"]), proc(102, 100, &["x"]));
        (train.disk, x.disk) = (None, None);
        let ours = proc(101, 100, &["idle"]);
        let mut s = sample(Instant::now(), vec![train, ours, x]);
        s.gpus = vec![
            card(vec![user(100, Some(90.0), 5), user(102, None, 1)], false),
            card(vec![user(100, Some(80.0), 7)], false),
        ];
        let on = |s: &Sample, i: usize| on_cards(s)(&s.procs[i]);
        assert_eq!(on(&s, 0), (Some(170.0), Some(12)));
        assert_eq!(on(&s, 1), (Some(0.0), Some(0)));
        assert_eq!(on(&s, 2), (None, Some(1)));
        // Where others' use is hidden, absence proves nothing about them.
        s.gpus = vec![card(Vec::new(), true)];
        assert_eq!(on(&s, 0), (None, None));
        assert_eq!(on(&s, 1), (Some(0.0), Some(0)));
        s.gpus.clear();
        assert_eq!(on(&s, 1), (None, None));
    }

    #[test]
    fn a_rate_is_since_the_last_sample() {
        let t0 = Instant::now();
        let mut old = proc(100, 1, &["a"]);
        (old.ticks, old.waited, old.disk) = (1000, Some(5_000_000_000), None);
        let mut now = old.clone();
        (now.ticks, now.waited) = (1100, Some(6_000_000_000));
        let mut fresh = proc(200, 100, &["b"]);
        fresh.ticks = 50;
        // The pid of the first, started later: not the same process.
        let mut reused = old.clone();
        (reused.id, reused.ticks) = ((100, 999), 20);

        let a = sample(t0, vec![old]);
        let b = sample(t0 + Duration::from_secs(2), vec![now, fresh, reused]);
        let used = usage(Some(&a), &b, 100);
        assert_eq!(used[&(100, 100)].cpu, 50.0);
        assert_eq!(used[&(100, 100)].wait, Some(50.0));
        assert_eq!(used[&(100, 100)].disk, None);
        assert_eq!(used[&(200, 200)].cpu, 25.0);
        assert_eq!(used[&(100, 999)].cpu, 10.0);
        assert_eq!(usage(None, &b, 100)[&(100, 100)].cpu, 0.0);
    }

    /// Being inside the kernel is a disk being read. Staying there without using
    /// any CPU is stuck.
    #[test]
    fn stuck_is_standing_still_inside_the_kernel() {
        let t0 = Instant::now();
        let mut last: Option<Sample> = None;
        for secs in [0, 2, 4, 6, 8, 10, 12] {
            let procs = (0..3).map(|i| {
                let mut p = proc(100 + i, 1, &["x"]);
                // Reading a disk, which takes some CPU, and out for a moment.
                p.ticks = if i == 1 { secs } else { 0 };
                p.state = if i == 2 && secs == 6 { 'S' } else { 'D' };
                p
            });
            let mut s = sample(t0 + Duration::from_secs(secs), procs.collect());
            s.follow(last.as_ref());
            let used = usage(last.as_ref(), &s, 100);
            let stuck = [100, 101, 102].map(|pid| used[&(pid, pid as u64)].stuck);
            assert_eq!(stuck, [(secs >= 10) as u32, 0, 0], "after {secs} s");
            let apps = group(last.as_ref(), &s, 100, &mut Names::default());
            assert_eq!(apps[0].used.stuck, (secs >= 10) as u32);
            last = Some(s);
        }
    }

    /// A process of somebody else's hides its disk use, and its control group
    /// does not.
    #[test]
    fn disk_use_is_told_by_control_group() {
        let t0 = Instant::now();
        let world = |at, bytes: u64| {
            let mut db = proc(300, 1, &["db"]);
            (db.unit, db.disk) = ("/system.slice/db.service".into(), None);
            let mut term = proc(100, 1, &["term"]);
            term.disk = Some(bytes / 2);
            let mut s = sample(at, vec![db, term]);
            for (unit, n) in [("/system.slice/db.service", bytes), (TERM, bytes)] {
                let disk = Some(n);
                let u = Unit {
                    disk,
                    ..Unit::default()
                };
                s.units.insert(unit.into(), u);
            }
            s
        };
        let (a, b) = (world(t0, 0), world(t0 + Duration::from_secs(2), 4000));
        let apps = group(Some(&a), &b, 100, &mut Names::default());
        let app = |name: &str| apps.iter().find(|x| x.name == name).unwrap();
        let services = app(SYSTEM);
        assert_eq!(services.used.disk, Some(2000.0));
        assert_eq!(services.programs[0].used.disk, Some(2000.0));
        assert_eq!(services.programs[0].processes[0].used.disk, None);
        // The whole group, and not only what its processes say.
        let term = app("Term");
        assert_eq!(term.used.disk, Some(2000.0));
        assert_eq!(term.programs[0].used.disk, Some(1000.0));
        // Not known before there are two samples.
        let apps = group(None, &b, 100, &mut Names::default());
        assert_eq!(
            apps.iter().find(|x| x.name == SYSTEM).unwrap().used.disk,
            None
        );
    }

    /// An app's group that is new or does not say is not left out of its sum,
    /// and one count shared by two groups is not added twice.
    #[test]
    fn an_app_is_never_short_of_a_group() {
        let t0 = Instant::now();
        let two = TERM.replace("-100.scope", "-101.scope");
        assert_ne!(two, TERM);
        let world = |at, bytes: u64| {
            let mut a = proc(100, 1, &["term"]);
            a.disk = Some(0);
            let mut b = proc(200, 1, &["copy"]);
            (b.unit, b.disk) = (two.clone(), Some(bytes));
            let mut s = sample(at, vec![a, b]);
            let quiet = Unit {
                disk: Some(0),
                ..Unit::default()
            };
            s.units.insert(TERM.into(), quiet);
            s
        };
        let (a, b) = (world(t0, 0), world(t0 + Duration::from_secs(2), 4000));
        let apps = group(Some(&a), &b, 100, &mut Names::default());
        assert_eq!(apps[0].used.disk, Some(2000.0));

        let service = "/system.slice/dev.service";
        let world = |at, bytes: u64| {
            let inside = |pid, sub: &str| {
                let mut p = proc(pid, 1, &["dev"]);
                (p.unit, p.disk) = (format!("{service}/{sub}"), None);
                p
            };
            let mut s = sample(at, vec![inside(1, "a"), inside(2, "b")]);
            for sub in ["a", "b"] {
                let u = Unit {
                    disk: Some(bytes),
                    disk_from: Some(service.into()),
                    ..Unit::default()
                };
                s.units.insert(format!("{service}/{sub}"), u);
            }
            s
        };
        let (a, b) = (world(t0, 0), world(t0 + Duration::from_secs(2), 4000));
        let apps = group(Some(&a), &b, 100, &mut Names::default());
        assert_eq!(apps[0].used.disk, Some(2000.0));
        assert!(apps[0].programs.iter().all(|p| p.used.disk.is_none()));
    }

    #[test]
    fn a_service_goes_by_its_unit_unless_that_is_an_address() {
        let at = |unit: &str, args: &[&str], pid| {
            let mut p = proc(pid, 1, args);
            p.unit = format!("/system.slice/{unit}");
            p
        };
        let s = sample(
            Instant::now(),
            vec![
                at("sshd.service", &["sshd-session"], 10),
                at("dbus-:1.2-org.example.Files@0.service", &["files"], 11),
                at("org.example.Shell@user.service", &["example-shell"], 12),
            ],
        );
        let apps = group(None, &s, 100, &mut Names::default());
        let mut names: Vec<&str> = apps[0].programs.iter().map(|p| &*p.name).collect();
        names.sort();
        assert_eq!(names, ["example-shell", "files", "sshd"]);
    }

    /// Nothing is lost and nothing is counted twice, whatever the shape.
    #[test]
    fn every_process_is_in_one_row() {
        let s = crate::collect::Machine::this().sample();
        let apps = group(None, &s, 100, &mut Names::default());
        let mut seen: Vec<Id> = apps
            .iter()
            .flat_map(|a| &a.programs)
            .flat_map(|p| &p.processes)
            .map(|p| p.proc.id)
            .collect();
        seen.sort();
        let mut all: Vec<Id> = s.procs.iter().map(|p| p.id).collect();
        all.sort();
        assert_eq!(seen, all);
    }
}

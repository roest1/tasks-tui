//! The one screen: the verdict on top, apps on the left, the row's facts in
//! the pane.

use crate::apps::{group, App, Kind, Names, Process, Program, Use, DESKTOP, KERNEL, SYSTEM};
use crate::collect::{Id, Machine, Pressure, Proc, Sample, Wait};
use crate::draw::{colour, meter, History, BOLD, DIM, FAINT, GRN, GRY, OFF, RED, YEL};
use crate::end::{theirs, End};
use crate::gpu::{made_up, Cards, Gpu};
use crate::verdict::{busiest, judge, killed, Verdict, SLOW, THINGS};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tui_core::width::{pad, rpad, truncate, width};
use tui_core::{Action, Flow, Pane, Row, Screen, Tick};

/// Often enough to watch, seldom enough to read a number before it changes.
const EVERY: Duration = Duration::from_secs(2);
/// What the pane says of a whole app or service that was lowered.
const GIVES_WAY: &str = "lowered: other apps go first";
/// Readings kept to go back through with `[`: three minutes of them.
const KEEP: usize = 90;
/// How long a process the kernel ended for memory is said on the top line.
const RECENT: Duration = Duration::from_secs(600);

/// Processes the kernel ended for want of memory while `tasks` watched.
#[derive(Debug, Clone)]
struct Kill {
    /// What they were in. `None` when that has gone with them.
    what: Option<String>,
    n: u64,
    at: Instant,
}

/// What a row is, and stays, while the list is sorted again around it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Nothing,
    Machine,
    /// By its place in the list, which the driver does not change.
    Gpu(usize),
    /// By `App::id`: two apps can have one name.
    App(String),
    Program(Id),
    Process(Id),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Cpu,
    Wait,
    Memory,
    Disk,
    Gpu,
}

pub struct Tasks {
    read: Box<dyn FnMut() -> Sample>,
    hz: u64,
    names: Names,
    /// The two readings on the screen: the last two, unless `[` went back.
    old: Option<Rc<Sample>>,
    now: Rc<Sample>,
    /// Every reading kept, the newest last.
    past: VecDeque<Rc<Sample>>,
    /// How many readings back from the newest the screen is. 0 is now.
    back: usize,
    apps: Vec<App>,
    verdict: Verdict,
    /// Oldest first.
    kills: Vec<Kill>,
    cpu_history: History,
    gpu_history: Vec<History>,
    sort: Sort,
    open: HashSet<Key>,
    /// While `/` looks for something everything is open, but for what has been
    /// closed since. `open` waits, and is what the list goes back to.
    searching: bool,
    shut: HashSet<Key>,
    /// The rows `/` has left, by their place in `shown`.
    left: Option<Vec<usize>>,
    /// The key of each row last handed out, and the one the cursor is on.
    shown: Vec<Key>,
    on: Key,
    due: Instant,
    /// Only on this machine: on a made-up one nothing may be ended.
    real: bool,
}

impl Tasks {
    pub fn of_this_machine() -> Self {
        let machine = Machine::this();
        let hz = machine.hz;
        let mut cards = Cards::of_this_machine();
        let read = move || {
            let mut s = machine.sample();
            s.gpus = cards.sample(&s.procs);
            s
        };
        let mut tasks = Self::reading(Box::new(read), hz, Names::of_this_machine());
        tasks.real = true;
        tasks
    }

    /// A made-up machine, as `dir/0`, `dir/1` and so on, a second apart. It
    /// stands still at the second, unless there are more. For pictures and for `shots/golden`, because a
    /// real process list is full of names that are nobody else's business.
    pub fn of_a_world(dir: &Path) -> Self {
        let at =
            |turn: &str| Machine::at(&dir.join(turn).join("proc"), &dir.join(turn).join("cgroup"));
        let there = |turn: &usize| dir.join(turn.to_string()).is_dir();
        let moments: Vec<Machine> = (0..)
            .take_while(there)
            .map(|n| at(&n.to_string()))
            .collect();
        let (last, start) = (moments.len().max(2) - 1, Instant::now());
        let gpus = made_up(&dir.join("gpus"));
        let mut turn = 0;
        let read = move || {
            let mut s = moments[turn].sample();
            s.gpus = gpus.clone();
            s.at = start + Duration::from_secs(turn as u64);
            // What is inside the kernel here has been for a while: there are no
            // ten seconds of samples to show it.
            for p in s.procs.iter_mut().filter(|p| turn == 0 && p.state == 'D') {
                p.still = Some(Duration::from_secs(60));
            }
            turn = last.min(turn + 1);
            s
        };
        let past = std::fs::read_to_string(dir.join("history")).unwrap_or_default();
        let names = Names::in_dirs(vec![dir.join("applications")]);
        let mut tasks = Self::reading(Box::new(read), 100, names);
        // A line of readings for the CPUs, then one for each card.
        let mut past = past.lines().map(|l| {
            let mut h = History::default();
            let numbers = l.split_whitespace().filter_map(|n| n.parse().ok());
            numbers.for_each(|n| h.push(n));
            h
        });
        tasks.cpu_history = past.next().unwrap_or_default();
        tasks.gpu_history = past.collect();
        tasks.refresh();
        // With no third moment, a third sample would show a machine on which
        // nothing happens.
        if last == 1 {
            tasks.due += Duration::from_secs(3600);
        }
        tasks
    }

    pub fn reading(mut read: Box<dyn FnMut() -> Sample>, hz: u64, names: Names) -> Self {
        let mut now = read();
        now.follow(None);
        let now = Rc::new(now);
        let mut s = Self {
            read,
            hz,
            names,
            old: None,
            past: VecDeque::from([now.clone()]),
            back: 0,
            now,
            apps: Vec::new(),
            verdict: Verdict::Unknown,
            kills: Vec::new(),
            cpu_history: History::default(),
            gpu_history: Vec::new(),
            sort: Sort::Cpu,
            open: HashSet::new(),
            searching: false,
            shut: HashSet::new(),
            left: None,
            shown: Vec::new(),
            on: Key::Machine,
            // A rate needs two samples. The second comes as soon as it can say
            // anything, not a whole turn later.
            due: Instant::now() + Duration::from_millis(400),
            real: false,
        };
        s.arrange();
        s
    }

    fn refresh(&mut self) {
        let last = self.past.back().cloned();
        let mut next = (self.read)();
        next.follow(last.as_deref());
        let next = Rc::new(next);
        self.past.push_back(next.clone());
        if self.back > 0 {
            // What is on the screen stays there while readings go on.
            self.back += 1;
        }
        if self.past.len() > KEEP {
            self.past.pop_front();
        }
        // Until it is the oldest kept, and that goes.
        self.back = self.back.min(self.past.len() - 1);
        self.due = Instant::now() + EVERY;
        if let Some(cpu) = last.as_deref().and_then(|l| cpu_between(l, &next)) {
            self.cpu_history.push(cpu);
        }
        self.gpu_history
            .resize_with(next.gpus.len(), History::default);
        for (h, g) in self.gpu_history.iter_mut().zip(&next.gpus) {
            if let Some(load) = g.load {
                h.push(load);
            }
        }
        self.show();
        // What was killed is news now, whatever moment is on the screen.
        let apps = match self.back {
            0 => None,
            _ => Some(group(last.as_deref(), &next, self.hz, &mut self.names)),
        };
        let apps = apps.as_deref().unwrap_or(self.apps.as_slice());
        for (what, n) in killed(last.as_deref(), &next, apps) {
            let at = next.at;
            self.kills.push(Kill { what, n, at });
        }
    }

    /// The readings `back` from the newest, on the screen.
    fn show(&mut self) {
        let at = self.past.len() - 1 - self.back;
        self.now = self.past[at].clone();
        self.old = at.checked_sub(1).map(|i| self.past[i].clone());
        self.arrange();
    }

    fn arrange(&mut self) {
        self.apps = group(self.old.as_deref(), &self.now, self.hz, &mut self.names);
        self.verdict = judge(self.old.as_deref(), &self.now, &self.apps);
        self.order();
    }

    /// Whether the kernel counts the disk use of any of these control groups.
    fn counted<'a>(&self, units: impl IntoIterator<Item = &'a String>) -> bool {
        let mut units = units.into_iter().filter_map(|u| self.now.units.get(u));
        units.any(|u| u.disk.is_some())
    }

    /// Back toward an earlier reading, or forward toward now, with the cursor
    /// held as it is while the list sorts itself.
    fn rewind(&mut self, back: usize) -> Flow {
        let back = back.min(self.past.len() - 1);
        if back == self.back {
            return Flow::Continue;
        }
        let held = self.held();
        self.back = back;
        self.show();
        self.rows();
        if let Some((_, at)) = held.and_then(|h| self.line_of(&h)) {
            self.on = self.shown[at].clone();
        }
        Flow::Retarget
    }

    /// How long before the newest reading the one on the screen was taken.
    fn ago(&self) -> Option<Duration> {
        let newest = self.past.back()?;
        (self.back > 0).then(|| newest.at.duration_since(self.now.at))
    }

    /// The verdict, and what the kernel ended for memory lately. Not the
    /// cause: whose memory ran out is not known.
    fn headline(&self) -> String {
        let mut line = self.verdict.line();
        // A state of the machine, beside the verdict: not who caused it.
        let heat = &self.now.heat;
        if let (true, Some(t)) = (heat.hot(), heat.cpu) {
            line += &format!(" \u{b7} CPU at {t:.0} \u{b0}C, near its limit");
        }
        let since = |old: &Rc<Sample>| heat.throttled_since(&old.heat);
        match self.old.as_ref().map_or(0, since) {
            0 => {}
            1 => line += " \u{b7} CPU slowed itself for heat just now",
            n => line += &format!(" \u{b7} CPU slowed itself for heat {n} times just now"),
        }
        if let Some((now, max)) = self.held_back() {
            line += &format!(
                " \u{b7} CPUs held to {:.1} of {:.1} GHz",
                now / 1000.0,
                max / 1000.0
            );
        }
        let now = self.now.at;
        let recent: Vec<&Kill> = (self.kills.iter().rev())
            // Gone back to before it, it has not happened yet.
            .skip_while(|k| k.at > now)
            .take_while(|k| now.duration_since(k.at) < RECENT)
            .collect();
        if let Some(last) = recent.first() {
            let mut names: Vec<String> = Vec::new();
            for k in &recent {
                let name = k.what.clone().unwrap_or("something that has gone".into());
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            line += &format!(
                " \u{b7} killed for memory {}: {}",
                ago(now.duration_since(last.at)),
                names.join(", ")
            );
        }
        line
    }

    /// The CPUs' speed and their most, where they are kept busy and run at
    /// under half of it: too hot, on battery, or told to save power.
    fn held_back(&self) -> Option<(f64, f64)> {
        let (now, max) = (self.now.heat.mhz?, self.now.heat.max_mhz?);
        // Of the whole machine, not of one CPU.
        let busy = self.cpu()? >= 50.0;
        (busy && now < max / 2.0).then_some((now, max))
    }

    /// Processes the kernel ended for memory in these control groups, since
    /// each was made.
    fn killed_in<'a>(&self, units: impl IntoIterator<Item = &'a String>) -> Option<u64> {
        let all = units
            .into_iter()
            .filter_map(|u| self.now.units.get(u)?.killed);
        Some(all.sum::<u64>()).filter(|&n| n > 0)
    }

    fn order(&mut self) {
        let by = self.sort;
        // Whole steps, so two rows a hair apart do not trade places every turn,
        // then memory, then the name, so a quiet machine's list stands still.
        let rank = |u: &Use| {
            let memory = u.memory >> 20;
            let first = match by {
                Sort::Cpu => u.cpu.round() as u64,
                Sort::Wait => u.wait.unwrap_or(0.0).round() as u64,
                Sort::Memory => memory,
                // In steps of 100K a second: a few writes come and go.
                Sort::Disk => (u.disk.unwrap_or(0.0) / 102_400.0).round() as u64,
                Sort::Gpu => u.gpu.unwrap_or(0.0).round() as u64,
            };
            // A model loaded and waiting holds a card without loading it.
            let second = match by {
                Sort::Gpu => u.gpu_memory.unwrap_or(0) >> 20,
                _ => 0,
            };
            std::cmp::Reverse((first, second, memory))
        };
        self.apps
            .sort_by(|a, b| (rank(&a.used), &a.name).cmp(&(rank(&b.used), &b.name)));
        for app in &mut self.apps {
            app.programs.sort_by_key(|a| (rank(&a.used), a.main));
        }
    }

    fn cpu(&self) -> Option<f64> {
        cpu_between(self.old.as_deref()?, &self.now)
    }

    fn find_program(&self, id: Id) -> Option<(&App, &Program)> {
        self.apps
            .iter()
            .find_map(|a| Some((a, a.programs.iter().find(|p| p.main == id)?)))
    }

    fn find_process(&self, id: Id) -> Option<(&App, &Process)> {
        self.apps.iter().find_map(|a| {
            let mut all = a.programs.iter().flat_map(|p| &p.processes);
            Some((a, all.find(|p| p.proc.id == id)?))
        })
    }

    /// Whether `l` and `enter` have anything to open here.
    fn opens(&self, key: &Key) -> bool {
        match key {
            Key::App(_) => true,
            Key::Program(id) => self
                .find_program(*id)
                .is_some_and(|(_, p)| p.processes.len() > 1),
            _ => false,
        }
    }

    fn is_open(&self, key: &Key) -> bool {
        if self.searching {
            self.opens(key) && !self.shut.contains(key)
        } else {
            self.open.contains(key)
        }
    }

    fn set_open(&mut self, key: Key, open: bool) {
        // `shut` is the same list the other way around.
        let (set, put) = if self.searching {
            (&mut self.shut, !open)
        } else {
            (&mut self.open, open)
        };
        if put {
            set.insert(key);
        } else {
            set.remove(&key);
        }
    }

    /// The row `key` is listed under.
    fn parent(&self, key: &Key) -> Option<Key> {
        let app = |id: Id| self.find_process(id).map(|(a, _)| Key::App(a.id.clone()));
        match key {
            Key::Program(id) => app(*id),
            Key::Process(id) => {
                let of = |p: &&Program| p.processes.iter().any(|q| q.proc.id == *id);
                let program = self.apps.iter().flat_map(|a| &a.programs).find(of)?;
                let listed = Key::Program(program.main);
                if self.shown.contains(&listed) {
                    Some(listed)
                } else {
                    app(*id)
                }
            }
            _ => None,
        }
    }

    /// What ending `key` would be about, or `None` for a row that is not a thing
    /// to end.
    fn to_end(&self, key: &Key) -> Option<(&App, String, Vec<&Proc>)> {
        let (app, name, procs): (&App, String, Vec<&Proc>) = match key {
            Key::Nothing | Key::Machine | Key::Gpu(_) => return None,
            Key::App(id) => {
                let app = self.apps.iter().find(|a| &a.id == id)?;
                let all = app.programs.iter().flat_map(|p| &p.processes);
                (app, app.name.clone(), all.map(|q| &q.proc).collect())
            }
            Key::Program(id) => {
                let (app, p) = self.find_program(*id)?;
                // The prompt it was started from stays, or ending a build would
                // close the terminal it was typed into.
                let prompt = |q: &&Process| crate::apps::name(&q.proc).1 == Kind::Prompt;
                let all = p.processes.iter().filter(|q| p.idle_shell || !prompt(q));
                (app, p.label(), all.map(|q| &q.proc).collect())
            }
            Key::Process(id) => {
                let (app, q) = self.find_process(*id)?;
                (app, crate::apps::name(&q.proc).0, vec![&q.proc])
            }
        };
        // A pile of services is a way to list them, not a thing to end.
        let pile = is_pile(app) && matches!(key, Key::App(_));
        (app.name != KERNEL && !pile).then_some((app, name, procs))
    }

    /// Why `x` is not offered for these, where there is something to say.
    fn spared(&self, procs: &[&Proc]) -> Option<&'static str> {
        if procs.iter().all(|p| theirs(p, self.real)) {
            Some("Not yours to end: it belongs to root or another user.")
        } else if procs.iter().any(|p| holds_the_login(p)) {
            Some("This is your whole login. Log out instead.")
        } else {
            None
        }
    }

    /// The question of ending what `key` is, or `None` where there is none. The
    /// footer names `x` only where there is one.
    fn end(&self, key: &Key) -> Option<End> {
        // Gone back, what is listed may have ended, and its pid be somebody
        // else's by now.
        if self.back > 0 {
            return None;
        }
        let (app, name, mut procs) = self.to_end(key)?;
        if self.spared(&procs).is_some() {
            return None;
        }
        let mut notes = Vec::new();
        let above = self.above_us();
        // Last, so that the rest have been told by the time we are gone.
        procs.sort_by_key(|p| above.contains(&p.id.0));
        if procs.iter().any(|p| above.contains(&p.id.0)) {
            notes.push("tasks is running in this, and closes with it.".into());
        }
        if procs.iter().any(|p| holds_the_desktop(p)) {
            notes.push("This logs you out and closes every app. Unsaved work is lost.".into());
        } else if app.name == DESKTOP {
            notes.push(
                "This is part of your desktop: something may stop working until it restarts."
                    .into(),
            );
        } else if is_pile(app) {
            notes.push("This is a service: systemd may start it again.".into());
        }
        match procs.iter().filter(|p| p.stuck()).count() {
            0 => {}
            n if n == procs.len() => notes.push(
                "It is inside the kernel, waiting on a disk or a driver, and acts on no \
                 signal until it comes out. Forcing it does not hurry that."
                    .into(),
            ),
            n => notes.push(format!(
                "{n} of these are inside the kernel, waiting on a disk or a driver, and \
                 end only when they come out."
            )),
        }
        let hidden = self.hidden();
        match procs.iter().filter(|p| hidden.contains(&p.id)).count() {
            0 => {}
            1 => notes.push("1 of these is hidden by your search, and ends too.".into()),
            n => notes.push(format!(
                "{n} of these are hidden by your search, and end too."
            )),
        }
        let end = End::new(name, &procs, notes, self.real);
        // Paused, the terminal `tasks` is in could not be told to go on, and a
        // paused desktop answers no key at all.
        let seen = seen_through(&self.now.procs, &above);
        let frozen = procs
            .iter()
            .any(|p| above.contains(&p.id.0) || seen.contains(&p.id.0) || holds_the_desktop(p));
        let end = if frozen { end.unpausable() } else { end };
        // An app is all of its control groups, and so is a service.
        let whole = match key {
            Key::App(_) => true,
            Key::Program(_) => is_pile(app),
            _ => false,
        };
        Some(if whole {
            end.whole(self.weighable(&procs))
        } else {
            end
        })
    }

    /// The systemd units these are in, and whether they are lowered. `None`
    /// unless every one is the user's own, and all are lowered or none.
    fn weighable(&self, procs: &[&Proc]) -> Option<(Vec<String>, bool)> {
        let ours = format!("/user@{}.service/", unsafe { libc::geteuid() });
        let mut units = Vec::new();
        let mut lowered = None;
        for p in procs {
            let unit = crate::collect::whole(&p.unit)?;
            if self.real && !unit.contains(&ours) {
                return None;
            }
            let low = self.now.units.get(&p.unit)?.lowered?;
            if *lowered.get_or_insert(low) != low {
                return None;
            }
            units.push(unit.rsplit('/').next()?.to_string());
        }
        units.sort();
        units.dedup();
        Some((units, lowered?))
    }

    /// Whether any of these control groups gives way to every other.
    fn lowered<'a>(&self, units: impl IntoIterator<Item = &'a String>) -> bool {
        let mut units = units.into_iter().filter_map(|u| self.now.units.get(u));
        units.any(|u| u.lowered == Some(true))
    }

    /// The processes whose row `/` has taken off the screen.
    fn hidden(&self) -> HashSet<Id> {
        let Some(left) = &self.left else {
            return HashSet::new();
        };
        let left: HashSet<usize> = left.iter().copied().collect();
        let gone = (0..self.shown.len()).filter(|i| !left.contains(i));
        gone.filter_map(|i| match &self.shown[i] {
            Key::Process(id) => Some(*id),
            key @ Key::Program(id) if !self.opens(key) => Some(*id),
            _ => None,
        })
        .collect()
    }

    /// This process and everything it was started from.
    fn above_us(&self) -> HashSet<i32> {
        match self.real {
            true => above(&self.now.procs, std::process::id() as i32),
            false => HashSet::new(),
        }
    }

    fn place(&self, key: &Key) -> Option<usize> {
        self.shown.iter().position(|k| k == key)
    }

    /// What the cursor is held to. Asked before a refresh, because afterwards
    /// the row it was on may be gone, and with it what that was inside of.
    fn held(&self) -> Option<Held> {
        let line = self.place(&self.on)?;
        let mut to = Vec::new();
        if self.searching {
            // What was looked for and found is what it is about. If that ends,
            // what it was in.
            let mut up = Some(self.on.clone());
            while let Some(key) = up {
                up = self.parent(&key);
                to.push((key, 0));
            }
        } else {
            let on = Some(self.on.clone()).filter(|k| self.is_open(k));
            if let Some(key) = on.or_else(|| self.parent(&self.on)) {
                let below = line - self.place(&key).unwrap_or(line).min(line);
                to.push((key, below));
            }
        }
        Some(Held { line, to })
    }

    /// The line the cursor was on, and the one it goes to.
    fn line_of(&self, held: &Held) -> Option<(usize, usize)> {
        let last = self.shown.len().checked_sub(1)?;
        let inside = held.to.iter().find_map(|(key, below)| {
            let top = self.place(key)?;
            // Not past the end of it, if something in it has ended.
            let mut at = top;
            while at < top + below && at < last && self.is_inside(&self.shown[at + 1], key) {
                at += 1;
            }
            Some(at)
        });
        Some((held.line, inside.unwrap_or(held.line).min(last)))
    }

    fn is_inside(&self, key: &Key, outer: &Key) -> bool {
        let mut up = self.parent(key);
        while let Some(k) = up {
            if &k == outer {
                return true;
            }
            up = self.parent(&k);
        }
        false
    }
}

/// Where the cursor stays while the list sorts itself.
///
/// On its line, whatever is listed there next: a cursor that went with its row
/// was taken away from someone moving down the list. But what has been opened is
/// being read, so on that, or on anything in it, the cursor goes where IT goes,
/// and keeps its line within it.
struct Held {
    line: usize,
    /// What it goes with instead, and how far below that: the first of these
    /// that is still there. The nearest open thing at or above the cursor, or
    /// in a search the very row.
    to: Vec<(Key, usize)>,
}

/// CPU, waiting, memory, disk and, on a machine with a card, GPU, each as wide
/// on every row, so they are columns.
fn columns(row: Row, used: &Use, known: bool, cards: bool) -> Row {
    let share = |n: Option<f64>, high: f64| match n.filter(|_| known) {
        None => (rpad("\u{2013}", 5), FAINT),
        Some(n) if n < 0.5 => (rpad("0", 5), FAINT),
        Some(n) => (
            rpad(&format!("{n:.0}%"), 5),
            if n >= high { YEL } else { GRY },
        ),
    };
    let (cpu, cpu_colour) = share(Some(used.cpu), 90.0);
    let (wait, wait_colour) = share(used.wait, 10.0);
    let (disk, disk_colour) = match used.disk.filter(|_| known) {
        None => ("\u{2013}".into(), FAINT),
        Some(n) if n < 512.0 => ("0".into(), FAINT),
        Some(n) => (bytes(n as u64), GRY),
    };
    let row = row
        .badged(cpu, cpu_colour)
        .badged(wait, wait_colour)
        .badged(rpad(&own(used.memory), 6), GRY)
        .badged(rpad(&disk, 6), disk_colour);
    if !cards {
        return row;
    }
    let (gpu, gpu_colour) = share(used.gpu, 90.0);
    row.badged(gpu, gpu_colour)
}

/// A word for a row whose processes are not simply running.
fn state(used: &Use) -> Option<&'static str> {
    if used.stuck > 0 {
        Some("stuck")
    } else if used.paused > 0 {
        Some("paused")
    } else {
        None
    }
}

/// What `/` finds a process by besides its name. The row has no room for any of
/// it, and the pane shows it.
fn findable(row: Row, p: &Proc) -> Row {
    let row = row.field("pid", p.id.0.to_string());
    let row = match &p.cwd {
        Some(cwd) => row.field("folder", shown(cwd)),
        None => row,
    };
    if p.args.is_empty() {
        return row;
    }
    row.field("command", p.args.join(" "))
}

/// The same number for the same thing, every time the list is made.
fn number(key: &Key) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

/// A program's own memory. All of them have some, so none is one whose memory
/// is not told, and a kernel thread.
fn own(memory: u64) -> String {
    match memory {
        0 => "\u{2013}".into(),
        n => bytes(n),
    }
}

fn bytes(n: u64) -> String {
    const G: f64 = (1u64 << 30) as f64;
    const M: f64 = (1u64 << 20) as f64;
    match n as f64 {
        0.0 => "0".into(),
        n if n >= G => format!("{:.1}G", n / G),
        n if n >= M => format!("{:.0}M", n / M),
        n => format!("{:.0}K", n / 1024.0),
    }
}

/// How hot it is and how fast it runs, where a sensor says.
fn heat_lines(h: &crate::heat::Heat) -> Vec<String> {
    let degrees = |t: f64, limit: Option<f64>| {
        let of = limit.map(|l| format!(" {DIM}of {l:.0} \u{b0}C at most{OFF}"));
        let hot = matches!(limit, Some(l) if t >= l - crate::heat::Heat::NEAR);
        let t = format!("{t:.0} \u{b0}C");
        format!(
            "{}{}",
            if hot { colour(YEL, &t) } else { t },
            of.unwrap_or_default()
        )
    };
    let mut out = Vec::new();
    out.push(fact(
        "temperature",
        &h.cpu.map_or(format!("{DIM}not measured{OFF}"), |t| {
            degrees(t, h.cpu_limit)
        }),
    ));
    if let (Some(now), Some(max)) = (h.mhz, h.max_mhz) {
        let now = format!(
            "{:.1} GHz {DIM}of {:.1} at most{OFF}",
            now / 1000.0,
            max / 1000.0
        );
        out.push(fact("speed", &now));
    }
    if let Some(t) = h.throttled() {
        let said = match (t.times, t.total) {
            (0, _) => format!("never {DIM}for heat since boot{OFF}"),
            (n, None) => format!("{n}\u{d7} {DIM}for heat since boot{OFF}"),
            (n, Some(all)) => format!(
                "{n}\u{d7} {DIM}for heat since boot, {:.1} s in those over{OFF}",
                all.as_secs_f64()
            ),
        };
        out.push(fact("slowed", &said));
    }
    for (i, f) in h.fans.iter().enumerate() {
        let name = if i == 0 { "fans" } else { "" };
        out.push(fact(name, &format!("{} rpm {DIM}{}{OFF}", f.rpm, f.name)));
    }
    for d in &h.disks {
        out.push(fact(&d.name, &degrees(d.celsius, d.limit)));
    }
    if let Some(b) = &h.battery {
        let left = b
            .percent
            .map(|p| format!(", {p:.0}% left"))
            .unwrap_or_default();
        let said = match (b.draining, b.watts) {
            (true, Some(w)) => format!("{w:.1} W {DIM}drawn by the whole machine{left}{OFF}"),
            (true, None) => format!("in use {DIM}(what it draws is not said){left}{OFF}"),
            (false, _) => format!("on mains {DIM}{}{OFF}", left.trim_start_matches(", ")),
        };
        out.push(fact("battery", &said));
    }
    out
}

/// The share of the machine's CPU time that was busy between two readings.
fn cpu_between(old: &Sample, new: &Sample) -> Option<f64> {
    let had = new.ticks.saturating_sub(old.ticks);
    let busy = new.busy.saturating_sub(old.busy);
    (had > 0).then(|| busy as f64 * 100.0 / had as f64)
}

/// How long, to the second.
fn how_long(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} s"),
        s => format!("{} min {} s", s / 60, s % 60),
    }
}

fn ago(d: Duration) -> String {
    match d.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

/// The longest wait of any of these control groups. Theirs do not add up: two can
/// wait at the same moment. What they are parts of waits this much or more.
fn most_of(groups: &[&Pressure]) -> Pressure {
    let most = |of: fn(&Pressure) -> Option<Wait>| {
        groups.iter().filter_map(|p| of(p)).reduce(|a, b| Wait {
            s10: a.s10.max(b.s10),
            s60: a.s60.max(b.s60),
            s300: a.s300.max(b.s300),
        })
    };
    Pressure {
        cpu: most(|p| p.cpu),
        memory: most(|p| p.memory),
        io: most(|p| p.io),
    }
}

fn wait_lines(p: &Pressure, cols: u16) -> Vec<String> {
    let cells = (cols as usize).saturating_sub(40).clamp(6, 30);
    let mut out = vec![format!(
        "{DIM}{}{} 10 s   1 min   5 min{OFF}",
        pad("waiting for", 12),
        " ".repeat(cells + 1)
    )];
    for t in THINGS {
        out.push(match t.of(p) {
            None => format!("{}{DIM}not measured{OFF}", pad(t.word(), 12)),
            Some(Wait { s10, s60, s300 }) => {
                format!(
                    "{}{} {:>4.0}%   {:>4.0}%   {:>4.0}%",
                    pad(t.word(), 12),
                    meter(s10 as f64, cells, Some(SLOW as f64)),
                    s10,
                    s60,
                    s300
                )
            }
        });
    }
    out
}

/// `text` over as many lines as it takes, cut anywhere: a path has no spaces.
fn wrap(text: &str, cells: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut used = 0;
    for c in text.chars() {
        let w = tui_core::width::char_width(c);
        if used + w > cells.max(8) {
            out.push(String::new());
            used = 0;
        }
        used += w;
        out.last_mut().expect("never empty").push(c);
    }
    out
}

fn fact(name: &str, value: &str) -> String {
    format!("{DIM}{}{OFF}{value}", pad(name, 12))
}

/// `group` where the disk use is a control group's: the kernel counts a write
/// there when it reaches the drive, and for a process when the process makes it,
/// so an app and a program in it can differ for some seconds.
fn use_lines(used: &Use, known: bool, group: bool) -> Vec<String> {
    let rate = |n: Option<f64>, unit: &str| match n {
        None => format!("{DIM}not measured{OFF}"),
        Some(_) if !known => format!("{DIM}measuring{OFF}"),
        Some(n) if unit == "%" => format!("{n:.0}%"),
        Some(n) if n < 1.0 => "none".into(),
        Some(n) => format!("{}/s", bytes(n as u64)),
    };
    let mut disk = rate(used.disk, "B");
    if group && known && used.disk.is_some_and(|n| n >= 1.0) {
        disk += &format!(" {DIM}as it reaches the drive{OFF}");
    }
    let mut out = vec![
        fact(
            "CPU",
            &format!("{} {DIM}of one CPU{OFF}", rate(Some(used.cpu), "%")),
        ),
        fact(
            "waiting",
            &format!(
                "{} {DIM}ready to run, no CPU free{OFF}",
                rate(used.wait, "%")
            ),
        ),
        fact(
            "memory",
            &format!("{} {DIM}of its own{OFF}", own(used.memory)),
        ),
        fact("disk", &disk),
    ];
    // Said where there is some: most of the time there is none.
    if let Some(n) = used.swap.filter(|&n| n > 0) {
        let n = format!("{} {DIM}moved to swap to make room{OFF}", bytes(n));
        out.insert(3, fact("swapped out", &n));
    }
    if used.stuck > 0 {
        let n = match used.stuck {
            1 => "1 process is".into(),
            n => format!("{n} processes are"),
        };
        out.push(fact(
            "stuck",
            &format!("{n} {DIM}inside the kernel, waiting on a disk or a driver{OFF}"),
        ));
    }
    // Said where there is something to say: most programs never touch a card.
    if used.gpu_memory.is_some_and(|n| n > 0) || used.gpu.is_some_and(|n| n > 0.0) {
        let memory = used.gpu_memory.map_or("\u{2013}".into(), bytes);
        let load = rate(used.gpu, "%");
        out.push(fact(
            "GPU",
            &format!("{load} {DIM}of one card, holding{OFF} {memory}"),
        ));
    }
    out
}

fn chart_cells(cols: u16) -> usize {
    (cols as usize).saturating_sub(2).clamp(20, 60)
}

/// The width of the terminal, for the title, which is told nothing about it.
fn terminal_cells() -> usize {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let got = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) };
    match size.ws_col {
        n if got == 0 && n > 0 => n as usize,
        _ => 80,
    }
}

impl Screen for Tasks {
    /// The verdict is the title, because that line is the only one that never
    /// scrolls away.
    fn title(&self) -> String {
        let index = match &self.verdict {
            Verdict::Unknown => GRY,
            Verdict::Fine => GRN,
            Verdict::Waiting { percent, .. } if *percent >= SLOW => RED,
            Verdict::Waiting { .. } | Verdict::Gpu { .. } => YEL,
        };
        // Gone back, it says so first: none of it is what is happening now.
        let line = match self.ago() {
            Some(ago) => format!("{} ago: {}", how_long(ago), self.headline()),
            None => self.headline(),
        };
        let line = truncate(&line, terminal_cells().saturating_sub(3));
        match self.ago() {
            Some(_) => format!("{} {BOLD}{line}", colour(YEL, "\u{25c2}")),
            None => format!("{} {BOLD}{line}", colour(index, "\u{25cf}")),
        }
    }

    fn rows(&mut self) -> Vec<Row> {
        let known = self.old.is_some();
        let cards = !self.now.gpus.is_empty();
        let mut rows = Vec::new();
        let mut keys = Vec::new();
        let mut put = |key: Key, row: Row| {
            rows.push(match &key {
                Key::Nothing => row,
                key => row.moves_as(number(key)),
            });
            keys.push(key);
        };

        let mut head = Row::leaf("app");
        head.selectable = false;
        let mark = |s: Sort| if s == self.sort { GRN } else { FAINT };
        head = head
            .badged(rpad("cpu", 5), mark(Sort::Cpu))
            .badged(rpad("wait", 5), mark(Sort::Wait))
            .badged(rpad("memory", 6), mark(Sort::Memory))
            .badged(rpad("disk/s", 6), mark(Sort::Disk));
        if cards {
            head = head.badged(rpad("gpu", 5), mark(Sort::Gpu));
        }
        put(Key::Nothing, head);
        let cpu = match self.cpu() {
            Some(n) => format!("{n:.0}%"),
            None => "\u{2013}".into(),
        };
        let used = self.now.memory_total - self.now.memory_available.min(self.now.memory_total);
        // On battery, what it draws is worth a glance: it is the time left.
        let draw = match &self.now.heat.battery {
            Some(b) if b.draining => match b.watts {
                Some(w) => format!(" \u{b7} on battery, {w:.0} W"),
                None => " \u{b7} on battery".into(),
            },
            _ => String::new(),
        };
        let mut machine = Row::leaf(self.now.host.clone())
            .detail(format!("whole machine{draw}"))
            .badged(rpad(&cpu, 5), GRY)
            .badged(rpad("", 5), GRY)
            .badged(rpad(&bytes(used), 6), GRY)
            .badged(rpad("", 6), GRY);
        if cards {
            machine = machine.badged(rpad("", 5), GRY);
        }
        put(Key::Machine, machine);
        for (i, g) in self.now.gpus.iter().enumerate() {
            let load = g.load.map_or("\u{2013}".into(), |n| format!("{n:.0}%"));
            let full = g.load.is_some_and(|n| n >= 90.0);
            let memory = g.memory_used.map_or("\u{2013}".into(), bytes);
            let row = Row::leaf(g.name.clone())
                .badged(rpad("", 5), GRY)
                .badged(rpad("", 5), GRY)
                .badged(rpad(&memory, 6), GRY)
                .badged(rpad("", 6), GRY)
                .badged(rpad(&load, 5), if full { YEL } else { GRY });
            put(Key::Gpu(i), row);
        }
        put(Key::Nothing, Row::spacer());

        for app in &self.apps {
            let key = Key::App(app.id.clone());
            let open = self.is_open(&key);
            let mut row = Row::leaf(app.name.clone());
            if let Some(state) = state(&app.used) {
                row = row.detail(state);
            }
            (row.group, row.expanded) = (true, open);
            put(key, columns(row, &app.used, known, cards));
            if !open {
                continue;
            }
            // A lone program says what the app's own row just said.
            let lone = app.programs.len() == 1;
            for p in &app.programs {
                let key = Key::Program(p.main);
                let open = lone || self.is_open(&key);
                if !lone {
                    let mut row = Row::leaf(p.label());
                    // Its one process has no row of its own to be found by.
                    if let [only] = p.processes.as_slice() {
                        row = findable(row, &only.proc);
                    }
                    row.depth = 1;
                    (row.group, row.expanded) = (p.processes.len() > 1, open);
                    let notes = [
                        if p.idle_shell {
                            "idle".into()
                        } else {
                            String::new()
                        },
                        if p.detached {
                            "detached".into()
                        } else {
                            String::new()
                        },
                        state(&p.used).unwrap_or_default().into(),
                    ];
                    let notes: Vec<String> = notes.into_iter().filter(|n| !n.is_empty()).collect();
                    if !notes.is_empty() {
                        row = row.detail(notes.join(" \u{b7} "));
                    }
                    put(key, columns(row, &p.used, known, cards));
                }
                if !open {
                    continue;
                }
                for q in &p.processes {
                    let mut row = Row::leaf(crate::apps::name(&q.proc).0);
                    row.depth = if lone { 1 } else { 2 } + q.depth.min(6);
                    let state = state(&q.used).map(|s| format!(" \u{b7} {s}"));
                    let detail = format!("{}{}", q.proc.id.0, state.unwrap_or_default());
                    row = findable(row.detail(detail), &q.proc);
                    put(Key::Process(q.proc.id), columns(row, &q.used, known, cards));
                }
            }
        }
        self.shown = keys;
        // Five columns leave a name little room, and a name that is cut loses
        // its folder, which is what tells two sessions apart. Disk goes first,
        // then waiting: the pane says both, and the verdict says waiting. Never
        // the column the list is sorted by.
        let gives: &'static [&'static [usize]] = match self.sort {
            Sort::Disk => &[&[1], &[2]],
            Sort::Wait => &[&[3], &[2]],
            _ => &[&[3], &[1]],
        };
        for row in rows.iter_mut().filter(|r| !r.badges.is_empty()) {
            row.spare = gives;
        }
        rows
    }

    fn footer(&self) -> String {
        let by = match self.sort {
            Sort::Cpu => "cpu",
            Sort::Wait => "wait",
            Sort::Memory => "memory",
            Sort::Disk => "disk",
            Sort::Gpu => "gpu",
        };
        let asks = self.to_end(&self.on).filter(|_| self.back == 0);
        let end = match asks.is_some_and(|(_, _, procs)| self.spared(&procs).is_none()) {
            true => "x end \u{b7} ",
            false => "",
        };
        let rewind = match self.back {
            0 => "[ back in time",
            _ => "[ ] back and forth in time",
        };
        format!("enter open \u{b7} {end}s sort: {by} \u{b7} {rewind}")
    }

    fn pane(&mut self, sel: usize, cols: u16, _rows: u16) -> Pane {
        let known = self.old.is_some();
        let cells = (cols as usize).saturating_sub(1);
        let mut out = Vec::new();
        let key = self.shown.get(sel).cloned().unwrap_or(Key::Nothing);
        match &key {
            Key::Nothing => {}
            Key::Machine => {
                out.push(format!("{BOLD}{}{OFF}", self.now.host));
                out.push(String::new());
                out.extend(wrap_words(&self.headline(), cells));
                out.push(String::new());
                out.extend(wait_lines(&self.now.pressure, cols));
                // Gone back to before one, it has not happened yet.
                let mut kills = self.kills.iter().rev().filter(|k| k.at <= self.now.at);
                if let Some(last) = kills.next() {
                    out.push(String::new());
                    out.push(format!("{DIM}killed for want of memory, while open{OFF}"));
                    for k in std::iter::once(last).chain(kills) {
                        let what = k.what.as_deref().unwrap_or("something that has gone");
                        let n = if k.n > 1 {
                            format!(" \u{d7}{}", k.n)
                        } else {
                            String::new()
                        };
                        let when = ago(self.now.at.duration_since(k.at));
                        out.push(format!(
                            "{}{n} {DIM}{when}{OFF}",
                            truncate(what, cells.saturating_sub(16))
                        ));
                    }
                }
                out.push(String::new());
                let total = self.now.memory_total;
                let used = total - self.now.memory_available.min(total);
                let cpu = self
                    .cpu()
                    .map_or("measuring".into(), |n| format!("{n:.0}%"));
                out.push(fact(
                    "CPU",
                    &format!("{cpu} {DIM}of {} CPUs{OFF}", self.now.cpus),
                ));
                out.push(fact(
                    "memory",
                    &format!("{} {DIM}of {}{OFF}", bytes(used), bytes(total)),
                ));
                let swap = match self.now.swap_total {
                    None => format!("{DIM}none on this machine{OFF}"),
                    Some(all) => {
                        let used = all.saturating_sub(self.now.swap_free);
                        format!("{} {DIM}of {}{OFF}", bytes(used), bytes(all))
                    }
                };
                out.push(fact("swap", &swap));
                out.extend(heat_lines(&self.now.heat));
                out.push(fact("processes", &self.now.procs.len().to_string()));
                out.push(String::new());
                out.push(format!("{DIM}CPU over time{OFF}"));
                out.extend(
                    self.cpu_history
                        .chart(chart_cells(cols), 4, EVERY.as_secs()),
                );
            }
            Key::Gpu(i) => {
                if let Some(g) = self.now.gpus.get(*i) {
                    out.extend(self.card(g, self.gpu_history.get(*i), cols));
                }
            }
            Key::App(id) => {
                let Some(app) = self.apps.iter().find(|a| &a.id == id) else {
                    return Pane::default();
                };
                out.push(format!("{BOLD}{}{OFF}", app.name));
                out.push(String::new());
                out.extend(use_lines(&app.used, known, self.counted(&app.units)));
                let processes: usize = app.programs.iter().map(|p| p.processes.len()).sum();
                if app.programs.len() > 1 {
                    out.push(fact("programs", &app.programs.len().to_string()));
                }
                out.push(fact("processes", &processes.to_string()));
                if self.lowered(&app.units) && !is_pile(app) {
                    out.push(fact("priority", GIVES_WAY));
                }
                if let Some(n) = self.killed_in(&app.units) {
                    out.push(fact("killed", &format!("{n} for memory since it started")));
                }
                // The kernel measures a control group, and an app can be a few.
                let units = app.units.iter().filter_map(|u| self.now.units.get(u));
                let units: Vec<&Pressure> = units.map(|u| &u.pressure).collect();
                if units.len() == 1 || (units.len() > 1 && !is_pile(app)) {
                    out.push(String::new());
                    out.extend(wait_lines(&most_of(&units), cols));
                    if units.len() > 1 {
                        let n = units.len();
                        out.push(format!("{DIM}the most any of its {n} groups waits{OFF}"));
                    }
                }
            }
            Key::Program(id) => {
                let Some((app, p)) = self.find_program(*id) else {
                    return Pane::default();
                };
                out.push(format!("{BOLD}{}{OFF} {DIM}in {}{OFF}", p.name, app.name));
                let group = is_pile(app) && self.counted(p.processes.first().map(|q| &q.proc.unit));
                out.push(String::new());
                out.extend(use_lines(&p.used, known, group));
                out.push(fact("processes", &p.processes.len().to_string()));
                // A service is a control group of its own.
                if is_pile(app) {
                    let unit = p.processes.first().map(|q| &q.proc.unit);
                    if self.lowered(unit) {
                        out.push(fact("priority", GIVES_WAY));
                    }
                    if let Some(n) = self.killed_in(unit) {
                        out.push(fact("killed", &format!("{n} for memory since it started")));
                    }
                }
                if let Some(main) = p.processes.iter().find(|q| q.proc.id == p.main) {
                    out.push(String::new());
                    out.extend(self.about(main, cells));
                }
            }
            Key::Process(id) => {
                let Some((app, q)) = self.find_process(*id) else {
                    return Pane::default();
                };
                let name = crate::apps::name(&q.proc).0;
                out.push(format!("{BOLD}{name}{OFF} {DIM}in {}{OFF}", app.name));
                out.push(String::new());
                out.extend(use_lines(&q.used, known, false));
                out.push(String::new());
                out.extend(self.about(q, cells));
            }
        }
        if let Some(why) = self.to_end(&key).and_then(|(_, _, p)| self.spared(&p)) {
            // Under the name: what it was started as can fill the pane.
            let said = wrap_words(why, cells).into_iter().map(|l| colour(YEL, &l));
            out.splice(2..2, said.chain([String::new()]));
        }
        Pane {
            image: None,
            lines: out,
        }
    }

    fn on_action(&mut self, action: Action, sel: usize) -> Flow {
        let Some(key) = self.shown.get(sel).cloned() else {
            return Flow::Continue;
        };
        match action {
            Action::Activate if self.is_open(&key) => {
                self.set_open(key, false);
                Flow::Dirty
            }
            Action::Activate | Action::Open if self.opens(&key) && !self.is_open(&key) => {
                self.set_open(key, true);
                Flow::Dirty
            }
            Action::Close if self.is_open(&key) => {
                self.set_open(key, false);
                Flow::Dirty
            }
            // `h` on something inside closes what it is inside of.
            Action::Close => match self.parent(&key) {
                Some(up) => {
                    self.set_open(up.clone(), false);
                    self.on = up;
                    Flow::Retarget
                }
                None => Flow::Continue,
            },
            Action::Key('[') => self.rewind(self.back + 1),
            Action::Key(']') => self.rewind(self.back.saturating_sub(1)),
            Action::Key('x') => match self.end(&key) {
                Some(end) => Flow::Push(Box::new(end)),
                None => Flow::Continue,
            },
            Action::Key('s') => {
                self.sort = match self.sort {
                    Sort::Cpu => Sort::Wait,
                    Sort::Wait => Sort::Memory,
                    Sort::Memory => Sort::Disk,
                    Sort::Disk if !self.now.gpus.is_empty() => Sort::Gpu,
                    Sort::Disk | Sort::Gpu => Sort::Cpu,
                };
                self.order();
                Flow::Retarget
            }
            _ => Flow::Continue,
        }
    }

    /// Everything is open while there is something to look for, because what is
    /// in a closed app is running all the same.
    fn searched(&mut self, on: bool, keep: Option<usize>) -> bool {
        // What was found stays in sight: what it is inside of stays open.
        let mut up = keep.and_then(|row| self.parent(self.shown.get(row)?));
        while let Some(key) = up {
            up = self.parent(&key);
            self.open.insert(key);
        }
        self.searching = on;
        self.shut.clear();
        true
    }

    fn narrowed(&mut self, left: Option<&[usize]>) -> bool {
        self.left = left.map(<[usize]>::to_vec);
        false
    }

    fn focus(&mut self, sel: usize) {
        if let Some(key) = self.shown.get(sel) {
            self.on = key.clone();
        }
    }

    /// The list sorts itself, and the cursor keeps its line while it does: see
    /// `Held`.
    fn tick(&mut self) -> Tick {
        let now = Instant::now();
        if now < self.due {
            return Tick::Wake(self.due - now);
        }
        let held = self.held();
        self.refresh();
        self.rows();
        match held.and_then(|h| self.line_of(&h)) {
            Some((was, at)) => {
                self.on = self.shown[at].clone();
                // Rows that match come and go above it, so the same place in
                // the list is not the same line.
                if was == at && !self.searching {
                    Tick::Changed
                } else {
                    Tick::Retarget
                }
            }
            None => Tick::Changed,
        }
    }

    fn initial_sel(&self) -> usize {
        self.place(&self.on).unwrap_or(1)
    }
}

impl Tasks {
    fn card(&self, g: &Gpu, history: Option<&History>, cols: u16) -> Vec<String> {
        let mut out = vec![format!("{BOLD}{}{OFF}", g.name), String::new()];
        let cells = (cols as usize).saturating_sub(40).clamp(6, 30);
        let none = || format!("{DIM}not measured{OFF}");
        let doing = g.engine.doing().map(|d| format!(" {DIM}{d}{OFF}"));
        let load = |n| {
            let bar = meter(n, cells, None);
            format!("{bar} {n:.0}%{}", doing.unwrap_or_default())
        };
        out.push(fact("load", &g.load.map_or_else(none, load)));
        let memory = match (g.memory_used, g.memory_total) {
            (Some(used), Some(total)) if total > 0 => {
                let bar = meter(used as f64 * 100.0 / total as f64, cells, None);
                format!("{bar} {} {DIM}of {}{OFF}", bytes(used), bytes(total))
            }
            _ => none(),
        };
        out.push(fact("memory", &memory));
        if let Some(t) = g.celsius {
            out.push(fact("temperature", &format!("{t:.0} \u{b0}C")));
        }
        if let Some(w) = g.watts {
            let of = g.watts_limit.map(|l| format!(" {DIM}of {l:.0} W{OFF}"));
            out.push(fact(
                "power",
                &format!("{w:.0} W{}", of.unwrap_or_default()),
            ));
        }
        if let Some(h) = history {
            out.push(String::new());
            out.push(format!("{DIM}load over time{OFF}"));
            out.extend(h.chart(chart_cells(cols), 4, EVERY.as_secs()));
        }
        out.push(String::new());
        let programs = self.on_card(g);
        if programs.is_empty() {
            out.push(format!("{DIM}no program on it{OFF}"));
        } else {
            out.push(format!(
                "{DIM}{}{}{}{OFF}",
                pad("program", 30),
                rpad("gpu", 6),
                rpad("memory", 8)
            ));
        }
        for (name, load, memory) in programs {
            let load = load.map_or("\u{2013}".into(), |n| format!("{n:.0}%"));
            out.push(format!(
                "{}{}{}",
                pad(&truncate(&name, 29), 30),
                rpad(&load, 6),
                rpad(&memory.map_or("\u{2013}".into(), bytes), 8)
            ));
        }
        if g.ours_only {
            out.push(format!("{DIM}only your own programs show here{OFF}"));
        }
        out
    }

    /// The programs on a card, the one using the most first, then the one
    /// holding the most.
    fn on_card(&self, g: &Gpu) -> Vec<(String, Option<f64>, Option<u64>)> {
        let mut out = Vec::new();
        for (app, p) in self
            .apps
            .iter()
            .flat_map(|a| a.programs.iter().map(move |p| (a, p)))
        {
            let mine = |pid| p.processes.iter().any(|q| q.proc.id.0 == pid);
            let users: Vec<_> = g.users.iter().filter(|u| mine(u.pid)).collect();
            if users.is_empty() {
                continue;
            }
            // By memory, which is known even while the card is idle.
            let holds = |q: &Process| {
                let its = users.iter().filter(|u| u.pid == q.proc.id.0);
                its.filter_map(|u| u.memory).sum::<u64>() as f64
            };
            let name = match busiest(p, holds) {
                helper if helper != p.name => helper,
                _ if app.programs.len() == 1 => app.name.clone(),
                _ => p.label(),
            };
            out.push((
                name,
                users.iter().map(|u| u.load).sum(),
                users.iter().map(|u| u.memory).sum(),
            ));
        }
        let rank = |l: &Option<f64>| l.map_or(0, |l| l.round() as u64);
        out.sort_by(|a, b| (rank(&b.1), b.2, &a.0).cmp(&(rank(&a.1), a.2, &b.0)));
        out
    }

    fn about(&self, q: &Process, cells: usize) -> Vec<String> {
        let p = &q.proc;
        let mut out = vec![fact("pid", &p.id.0.to_string())];
        if let Some(tty) = &p.tty {
            out.push(fact("terminal", tty));
        }
        if p.nice > 0 {
            out.push(fact(
                "priority",
                &format!(
                    "lowered {DIM}(nice {}): the rest of its app goes first{OFF}",
                    p.nice
                ),
            ));
        }
        if let Some(cwd) = &p.cwd {
            out.push(fact("folder", &shown(cwd)));
        }
        if !p.args.is_empty() {
            out.push(String::new());
            out.push(format!("{DIM}started as{OFF}"));
            out.extend(wrap(&p.args.join(" "), cells));
        }
        out
    }
}

/// A process and everything it was started from.
fn above(procs: &[Proc], from: i32) -> HashSet<i32> {
    let parents: HashMap<i32, i32> = procs.iter().map(|p| (p.id.0, p.ppid)).collect();
    let (mut above, mut at) = (HashSet::new(), from);
    while above.insert(at) {
        match parents.get(&at) {
            Some(&up) if up > 0 => at = up,
            _ => break,
        }
    }
    above
}

/// Programs that keep terminals of their own and are looked at through another.
/// What runs in one was started by its server, which no terminal started.
const KEEPERS: [&str; 5] = ["tmux", "screen", "zellij", "dtach", "abduco"];

/// The terminals `tasks` may be looked at through when it runs in a keeper:
/// each that has the same keeper in it. Which of them shows it is not known.
fn seen_through(procs: &[Proc], above_us: &HashSet<i32>) -> HashSet<i32> {
    // tmux calls itself `tmux: server` and `tmux: client`.
    let keeper = |p: &Proc| {
        let name = p.comm.split(':').next().unwrap_or_default().to_lowercase();
        KEEPERS.into_iter().find(|k| *k == name)
    };
    let ours: HashSet<&str> = (procs.iter().filter(|p| above_us.contains(&p.id.0)))
        .filter_map(keeper)
        .collect();
    procs
        .iter()
        .filter(|p| keeper(p).is_some_and(|k| ours.contains(k)))
        .flat_map(|p| above(procs, p.id.0))
        .collect()
}

fn is_pile(app: &App) -> bool {
    [SYSTEM, DESKTOP].contains(&app.name.as_str())
}

/// The user's own systemd, which everything else of theirs is started by. Even
/// asking it to close ends the whole login.
fn holds_the_login(p: &Proc) -> bool {
    p.unit.contains("/user@") && p.unit.ends_with("/init.scope")
}

/// What a desktop cannot go on without. By its unit for the bus, because there
/// is a second one, for accessibility, that it can.
fn holds_the_desktop(p: &Proc) -> bool {
    let bus = ["/dbus-broker.service", "/dbus.service"];
    let ours = p.unit.contains("/user@");
    ours && (p.comm == "gnome-shell" || bus.iter().any(|b| p.unit.ends_with(b)))
}

/// A path as a person writes it, and the same in a picture whoever took it.
fn shown(path: &Path) -> String {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
    let path = match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    };
    path.replace(char::is_control, " ")
}

fn wrap_words(text: &str, cells: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![String::new()];
    for word in text.split(' ') {
        let line = out.last_mut().expect("never empty");
        if !line.is_empty() && width(line) + 1 + width(word) > cells {
            out.push(word.into());
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::tests::{on, proc, sample};
    use tui_core::width::unstyled;

    /// `busy` is which of two programs the second sample finds working.
    fn screen(busy: i32) -> Tasks {
        let t0 = Instant::now();
        let mut turn = 0;
        let read = move || {
            let at = t0 + Duration::from_secs(turn);
            turn += 1;
            let mut a = on(proc(110, 100, &["alpha"]), "pts/0", "/src");
            let mut b = on(proc(120, 100, &["beta"]), "pts/1", "/src");
            let helper = proc(121, 120, &["helper"]);
            let hot = if busy == 110 { &mut a } else { &mut b };
            hot.ticks = turn * 100;
            sample(at, vec![proc(100, 1, &["term"]), a, b, helper])
        };
        Tasks::reading(Box::new(read), 100, Names::default())
    }

    /// The app of `apps::tests::TERM`.
    fn term() -> Key {
        Key::App("org.example.Term".into())
    }

    fn at(s: &mut Tasks, label: &str) -> usize {
        let rows = s.rows();
        let is = |r: &Row| r.label.split(" \u{b7} ").next() == Some(label);
        let found = rows.iter().position(is);
        found.unwrap_or_else(|| panic!("no {label} in {rows:?}"))
    }

    fn press(s: &mut Tasks, action: Action, label: &str) -> Flow {
        let sel = at(s, label);
        s.focus(sel);
        s.on_action(action, sel)
    }

    #[test]
    fn an_app_opens_into_programs_and_they_into_processes() {
        let mut s = screen(110);
        assert!(s.rows().iter().all(|r| !r.label.starts_with("beta")));
        press(&mut s, Action::Open, "Term");
        press(&mut s, Action::Open, "beta");
        assert!(at(&mut s, "helper") > at(&mut s, "beta"));
        // Nothing to open: `l` moves on into the pane.
        assert!(matches!(
            press(&mut s, Action::Open, "helper"),
            Flow::Continue
        ));
        press(&mut s, Action::Close, "helper");
        assert_eq!(s.on, Key::Program((120, 120)));
        assert!(s.rows().iter().all(|r| r.label != "helper"));
        press(&mut s, Action::Close, "beta");
        assert_eq!(s.on, term());
        assert!(s.rows().iter().all(|r| !r.label.starts_with("beta")));
    }

    fn tick(s: &mut Tasks) -> Tick {
        s.due = Instant::now();
        s.tick()
    }

    /// A browser from a package and the same one from Flatpak: two apps with one
    /// name. `x` is about the one the cursor is on, and opening one opens it.
    #[test]
    fn two_apps_of_one_name_are_two() {
        let dir = std::env::temp_dir().join(format!("tasks-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for id in ["web-browser", "org.example.Web"] {
            let entry = "[Desktop Entry]\nName=Web Browser\n";
            std::fs::write(dir.join(format!("{id}.desktop")), entry).unwrap();
        }
        let t0 = Instant::now();
        let read = move || {
            let slice = "/user.slice/user-1.slice/user@1.service/app.slice";
            let mut a = proc(300, 1, &["web"]);
            a.unit = format!("{slice}/app-gnome-web\\x2dbrowser-300.scope");
            let mut b = proc(400, 1, &["web"]);
            b.unit = format!("{slice}/app-flatpak-org.example.Web-400.scope");
            sample(t0, vec![a, b])
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::in_dirs(vec![dir.clone()]));
        let rows = s.rows();
        let last = rows.len() - 1;
        for (sel, id, pid) in [
            (last - 1, "org.example.Web", 400),
            (last, "web-browser", 300),
        ] {
            let (_, name, procs) = s.to_end(&s.shown[sel]).unwrap();
            assert_eq!(procs[0].id.0, pid, "row {sel} is not what x would end");
            assert_eq!(name, format!("Web Browser \u{b7} {id}"));
            assert_eq!(name, rows[sel].label);
        }
        s.on_action(Action::Open, last);
        assert_eq!(s.rows().len(), rows.len() + 1, "one of the two is open");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `beta` goes to the top. Closed, it goes there without the cursor, which
    /// is on `alpha` then, and nothing moved for whoever is at the keys.
    #[test]
    fn the_cursor_stays_on_its_line() {
        let mut s = screen(120);
        press(&mut s, Action::Open, "Term");
        let was = at(&mut s, "beta");
        s.focus(was);
        assert!(matches!(tick(&mut s), Tick::Changed));
        assert!(at(&mut s, "beta") < was);
        assert_eq!(at(&mut s, "alpha"), was);
        assert_eq!(s.on, Key::Program((110, 110)));
        assert!(matches!(s.tick(), Tick::Wake(_)));
    }

    /// Opened, it is being read, and so is what is in it.
    #[test]
    fn the_cursor_goes_with_what_is_open() {
        for on in ["beta", "helper"] {
            let mut s = screen(120);
            press(&mut s, Action::Open, "Term");
            press(&mut s, Action::Open, "beta");
            let was = at(&mut s, on);
            s.focus(was);
            assert!(matches!(tick(&mut s), Tick::Retarget), "{on}");
            let now = at(&mut s, on);
            assert!(now < was);
            assert_eq!(s.initial_sel(), now);
            assert!(matches!(tick(&mut s), Tick::Changed));
        }
    }

    /// What `app` does with `/word`: everything open, and the rows that match.
    fn search(s: &mut Tasks, word: &str) -> Vec<String> {
        s.searched(true, None);
        let rows = s.rows();
        let left = tui_core::filter::visible(&rows, word);
        s.narrowed(Some(&left));
        left.iter().map(|&i| rows[i].label.clone()).collect()
    }

    /// Everything is closed, and what is looked for is running all the same.
    #[test]
    fn a_process_is_found_in_a_closed_app() {
        let mut s = screen(120);
        assert_eq!(
            search(&mut s, "helper"),
            ["Term", "beta \u{b7} src", "helper"]
        );
        // By what the row does not show: its number, and its folder.
        assert_eq!(
            search(&mut s, "pid:121"),
            ["Term", "beta \u{b7} src", "helper"]
        );
        assert_eq!(
            search(&mut s, "folder:/src alpha"),
            ["Term", "alpha \u{b7} src"]
        );
        assert!(search(&mut s, "nobody").is_empty());

        // The list sorts itself, and the cursor stays on what was found.
        search(&mut s, "helper");
        let was = at(&mut s, "helper");
        s.focus(was);
        assert!(matches!(tick(&mut s), Tick::Retarget));
        assert_eq!(s.on, Key::Process((121, 121)));

        // The search over, it is still in sight, and nothing else is open.
        let found = at(&mut s, "helper");
        s.searched(false, Some(found));
        s.narrowed(None);
        s.rows();
        assert!(s.shown.contains(&Key::Process((121, 121))));
        assert_eq!(s.open.len(), 2);
    }

    #[test]
    fn a_search_given_up_leaves_the_list_as_it_was() {
        let mut s = screen(120);
        let before = s.rows().len();
        search(&mut s, "helper");
        // Closed while searching, which is no business of the list's.
        press(&mut s, Action::Close, "beta");
        assert!(s.rows().iter().all(|r| r.label != "helper"));
        s.searched(false, None);
        assert_eq!(s.rows().len(), before);
        assert!(s.open.is_empty() && s.shut.is_empty());
    }

    /// Only `helper` is on the screen, and `x` on the app ends the others too.
    #[test]
    fn ending_says_what_the_search_hides() {
        let mut s = screen(120);
        let said = |s: &mut Tasks| {
            let mut end = s.end(&term()).expect("an app can be ended");
            end.pane(0, 100, 40).lines.join("\n")
        };
        assert!(!said(&mut s).contains("your search"));
        search(&mut s, "helper");
        assert!(said(&mut s).contains("3 of these are hidden by your search, and end too."));
        assert!(!said(&mut s).contains("4 of these"));
    }

    /// The last thing in an open program ended: the cursor stays in the
    /// program, and does not fall onto the next one.
    #[test]
    fn the_cursor_does_not_fall_out_of_what_is_open() {
        let t0 = Instant::now();
        let mut turn = 0;
        let read = move || {
            turn += 1;
            let mut procs = vec![
                proc(100, 1, &["term"]),
                on(proc(110, 100, &["alpha"]), "pts/0", "/src"),
                on(proc(120, 100, &["beta"]), "pts/1", "/src"),
                proc(111, 110, &["one"]),
                proc(112, 110, &["two"]),
            ];
            if turn > 2 {
                procs.pop();
            }
            sample(t0 + Duration::from_secs(turn), procs)
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        s.refresh();
        press(&mut s, Action::Open, "Term");
        press(&mut s, Action::Open, "alpha");
        let was = at(&mut s, "two");
        s.focus(was);
        assert!(matches!(tick(&mut s), Tick::Retarget));
        assert_eq!(s.on, Key::Process((111, 111)));
    }

    /// Said on the top line for ten minutes, and listed in the machine's pane
    /// for as long as `tasks` is open.
    #[test]
    fn a_process_killed_for_memory_is_said() {
        let t0 = Instant::now();
        let mut turn = 0;
        let read = move || {
            let secs = [0, 2, 4, 700][turn.min(3)];
            let n = [0, 0, 1, 1][turn.min(3)];
            turn += 1;
            let mut s = sample(
                t0 + Duration::from_secs(secs),
                vec![proc(100, 1, &["term"])],
            );
            let unit = crate::collect::Unit {
                killed: Some(n),
                ..Default::default()
            };
            s.units.insert(crate::apps::tests::TERM.into(), unit);
            s.killed = Some(n);
            s
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        s.refresh();
        assert!(!s.headline().contains("killed"));
        s.refresh();
        assert!(s
            .headline()
            .ends_with(" \u{b7} killed for memory just now: Term"));
        let pane = |s: &mut Tasks| {
            s.rows();
            s.pane(1, 80, 40).lines.join("\n")
        };
        assert!(pane(&mut s).contains("killed for want of memory"));
        let sel = at(&mut s, "Term");
        assert!(s
            .pane(sel, 80, 40)
            .lines
            .join("\n")
            .contains("1 for memory since it started"));
        s.refresh();
        assert!(!s.headline().contains("killed"));
        assert!(pane(&mut s).contains("11 min ago"));
        // Before it happened, neither says it.
        s.rewind(2);
        assert!(!s.headline().contains("killed"));
        assert!(!pane(&mut s).contains("killed for want of memory"));
    }

    /// A process that stayed inside the kernel is said to be stuck, and `x`
    /// says that a signal waits for it to come out.
    #[test]
    fn a_stuck_process_is_said_to_be() {
        let t0 = Instant::now();
        let mut turn = 0;
        let read = move || {
            turn += 1;
            let mut copy = on(proc(110, 100, &["rsync"]), "pts/0", "/src");
            copy.state = 'D';
            let procs = vec![proc(100, 1, &["term"]), copy];
            sample(t0 + Duration::from_secs(turn * 6), procs)
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        s.refresh();
        let sel = at(&mut s, "Term");
        assert_eq!(s.rows()[sel].detail, None, "six seconds can be a slow disk");
        s.refresh();
        let rows = s.rows();
        let term = rows.iter().find(|r| r.label.starts_with("Term")).unwrap();
        assert_eq!(term.detail.as_deref(), Some("stuck"));
        press(&mut s, Action::Open, "Term");
        let sel = at(&mut s, "rsync");
        assert_eq!(s.rows()[sel].detail.as_deref(), Some("stuck"));
        let pane = s.pane(sel, 100, 40).lines.join("\n");
        assert!(pane.contains("1 process is"), "{pane}");
        let mut end = s.end(&Key::Program((110, 110))).unwrap();
        let said = end.pane(0, 100, 40).lines.join("\n");
        assert!(
            said.contains("acts on no signal until it comes out"),
            "{said}"
        );
    }

    #[test]
    fn a_row_that_is_gone_sends_the_cursor_to_the_machine() {
        let mut s = screen(110);
        s.rows();
        s.on = Key::Process((9, 9));
        assert_eq!(s.initial_sel(), 1);
        assert_eq!(s.shown[1], Key::Machine);
    }

    /// Before the second sample there is no rate, and a 0 would be made up.
    #[test]
    fn nothing_is_said_to_be_idle_before_it_was_measured() {
        let mut s = screen(110);
        let sel = at(&mut s, "Term");
        assert_eq!(s.rows()[sel].badges[0].0.trim(), "\u{2013}");
        s.refresh();
        let sel = at(&mut s, "Term");
        assert_eq!(s.rows()[sel].badges[0].0.trim(), "100%");
        assert_eq!(s.rows()[sel].badges[1].0.trim(), "\u{2013}");
    }

    #[test]
    fn ending_a_program_leaves_the_prompt_it_was_typed_at() {
        let t0 = Instant::now();
        let read = move || {
            let mut unit = proc(300, 1, &["shell"]);
            unit.unit = "/user.slice/user-1.slice/user@1.service/session.slice/x.service".into();
            let mut thread = proc(2, 0, &["kthreadd"]);
            thread.kernel = true;
            let procs = vec![
                proc(100, 1, &["term"]),
                on(proc(110, 100, &["bash"]), "pts/0", "/src"),
                on(proc(111, 110, &["make"]), "pts/0", "/src"),
                on(proc(112, 111, &["cc"]), "pts/0", "/src"),
                on(proc(120, 100, &["bash"]), "pts/1", "/src"),
                unit,
                thread,
            ];
            sample(t0, procs)
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        s.real = false;
        let pane = |s: &Tasks, key: Key| {
            let lines = s.end(&key).map(|mut e| e.pane(0, 80, 30).lines.join("\n"));
            lines.map(|l| tui_core::width::unstyled(&l).into_owned())
        };
        let make = pane(&s, Key::Program((111, 111))).unwrap();
        assert!(make.contains("ends 2 processes"), "{make}");
        assert!(make.contains("make") && make.contains("cc") && !make.contains("bash"));
        // A prompt with nothing in it is what was picked.
        assert!(pane(&s, Key::Program((120, 120))).unwrap().contains("bash"));
        assert!(pane(&s, term()).unwrap().contains("ends 5"));
        let service = pane(&s, Key::Process((300, 300))).unwrap();
        assert!(service.contains("may stop working"), "{service}");
        for none in [DESKTOP, KERNEL] {
            assert_eq!(pane(&s, Key::App(none.into())), None);
        }
        assert_eq!(pane(&s, Key::Machine), None);
        let sel = s.rows().iter().position(|r| r.label == "Term").unwrap();
        assert!(matches!(s.on_action(Action::Key('x'), sel), Flow::Push(_)));
    }

    /// What cannot be ended does not look as if it could: no `x` in the footer,
    /// no question, and the reason beside the row.
    #[test]
    fn x_is_offered_only_where_it_can_end_something() {
        let t0 = Instant::now();
        let read = move || {
            let user = "/user.slice/user-1.slice/user@1.service";
            let unit = |pid, name: &str, unit: String| {
                let mut p = proc(pid, 1, &[name]);
                p.unit = unit;
                p
            };
            let slice = |name: &str| format!("{user}/session.slice/{name}.service");
            let mut sudo = on(proc(111, 110, &["sudo"]), "pts/0", "/src");
            let mut sshd = unit(50, "sshd", "/system.slice/sshd.service".into());
            (sudo.disk, sshd.disk) = (None, None);
            let procs = vec![
                unit(40, "systemd", format!("{user}/init.scope")),
                unit(41, "(sd-pam)", format!("{user}/init.scope")),
                unit(42, "gnome-shell", slice("org.gnome.Shell@user")),
                unit(43, "dbus-broker", slice("dbus-broker")),
                unit(44, "dbus-broker", slice("at-spi-dbus-bus")),
                unit(45, "pipewire", slice("pipewire")),
                sshd,
                proc(100, 1, &["term"]),
                on(proc(110, 100, &["bash"]), "pts/0", "/src"),
                sudo,
            ];
            sample(t0, procs)
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        // Everything is open, so every row can be stood on.
        s.searched(true, None);
        s.rows();
        let mut asked = |key: Key| {
            let sel = s.place(&key).unwrap_or_else(|| panic!("no row {key:?}"));
            s.focus(sel);
            let offered = s.footer().contains("x end");
            let beside = s.pane(sel, 200, 40).lines.join("\n");
            match s.on_action(Action::Key('x'), sel) {
                Flow::Push(mut end) => {
                    assert!(offered, "{key:?}");
                    Ok(end.pane(0, 200, 40).lines.join("\n"))
                }
                _ => {
                    assert!(!offered, "{key:?}");
                    Err(beside)
                }
            }
        };
        let program = |pid: i32| Key::Program((pid, pid as u64));
        let process = |pid: i32| Key::Process((pid, pid as u64));

        for login in [program(40), process(40), process(41)] {
            assert!(asked(login).unwrap_err().contains("Log out instead"));
        }
        // The only service there is has no row of its own over its process.
        for root in [process(50), program(111)] {
            assert!(asked(root).unwrap_err().contains("Not yours to end"));
        }
        for desktop in [program(42), program(43)] {
            assert!(asked(desktop).unwrap().contains("logs you out"));
        }
        for service in [program(44), program(45)] {
            assert!(asked(service).unwrap().contains("may stop working"));
        }
        // Some of it is ours, and the rest is said to stay.
        let term = asked(term()).unwrap();
        assert!(term.contains("ends 2 processes") && term.contains("1 belong"));
        for none in [Key::Machine, Key::App(SYSTEM.into())] {
            asked(none).unwrap_err();
        }
    }

    /// Two cards, one full and one held by a model that is waiting.
    #[test]
    fn a_card_lists_the_programs_on_it() {
        let t0 = Instant::now();
        let mut turn = 0;
        let read = move || {
            turn += 1;
            let procs = vec![
                proc(100, 1, &["term"]),
                on(proc(110, 100, &["train"]), "pts/0", "/src"),
                on(proc(120, 100, &["serve"]), "pts/1", "/src"),
            ];
            let mut s = sample(t0 + Duration::from_secs(turn), procs);
            let user = |pid, load, gb: u64| crate::gpu::User {
                pid,
                load: Some(load),
                memory: Some(gb << 30),
            };
            s.gpus = vec![
                Gpu {
                    name: "Card #0".into(),
                    load: Some(97.0),
                    users: vec![user(110, 97.0, 20)],
                    ..Gpu::default()
                },
                Gpu {
                    name: "Card #1".into(),
                    load: Some(0.0),
                    users: vec![user(120, 0.0, 30), user(110, 0.0, 1)],
                    ..Gpu::default()
                },
            ];
            s
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        s.refresh();
        let pane = |s: &mut Tasks, label: &str| {
            let sel = at(s, label);
            let text = s.pane(sel, 80, 40).lines.join("\n");
            tui_core::width::unstyled(&text).into_owned()
        };
        let first = pane(&mut s, "Card #0");
        assert!(
            first.contains("train") && !first.contains("serve"),
            "{first}"
        );
        assert!(first.contains("not measured") && first.contains("97%"));
        let second = pane(&mut s, "Card #1");
        // Neither is loading it: the one holding more comes first.
        assert!(second.find("serve") < second.find("train"), "{second}");
        for _ in 0..4 {
            s.on_action(Action::Key('s'), 1);
        }
        assert_eq!(s.sort, Sort::Gpu);
        press(&mut s, Action::Open, "Term");
        assert!(at(&mut s, "train") < at(&mut s, "serve"));
        assert!(s.end(&Key::Gpu(0)).is_none());
        s.on_action(Action::Key('s'), 1);
        assert_eq!(s.sort, Sort::Cpu);
    }

    #[test]
    fn every_row_has_a_pane_that_fits() {
        let mut s = screen(110);
        s.refresh();
        for label in ["Term", "beta"] {
            press(&mut s, Action::Open, label);
        }
        let n = s.rows().len();
        assert_eq!(n, s.shown.len());
        for sel in 0..n {
            for line in s.pane(sel, 60, 40).lines {
                assert!(width(&tui_core::width::unstyled(&line)) <= 60, "{line:?}");
            }
        }
    }

    /// Inside tmux, what started `tasks` is tmux's server, and the terminal it is
    /// seen through is above its client.
    #[test]
    fn the_terminal_around_tmux_is_seen_through() {
        let named = |pid, up, comm: &str| {
            let mut p = proc(pid, up, &["x"]);
            p.comm = comm.into();
            p
        };
        let procs = [
            named(10, 1, "wezterm-gui"),
            named(11, 10, "bash"),
            named(12, 11, "tmux: client"),
            named(20, 1, "tmux: server"),
            named(21, 20, "bash"),
            named(22, 21, "tasks"),
            named(30, 1, "browser"),
        ];
        let us = above(&procs, 22);
        assert_eq!(us, HashSet::from([22, 21, 20, 1]));
        let seen = seen_through(&procs, &us);
        assert!(seen.contains(&10) && seen.contains(&12) && !seen.contains(&30));
        // Not in tmux, somebody else's tmux is nothing to us.
        assert!(seen_through(&procs, &above(&procs, 30)).is_empty());
    }

    /// An app of two groups, as every browser built on Chromium is: what is
    /// known of each is not lost for there being two.
    #[test]
    fn an_app_waits_as_much_as_the_group_that_waits_most() {
        use crate::apps::tests::TERM;
        let two = TERM.replace("-100.scope", "-101.scope");
        let read = move || {
            let mut b = proc(200, 1, &["other"]);
            b.unit = two.clone();
            let mut s = sample(Instant::now(), vec![proc(100, 1, &["term"]), b]);
            for (unit, s10, s60) in [(TERM, 40.0, 3.0), (&two, 7.0, 21.0)] {
                let wait = Wait {
                    s10,
                    s60,
                    s300: 0.0,
                };
                let pressure = Pressure {
                    cpu: Some(wait),
                    ..Pressure::default()
                };
                let unit_of = crate::collect::Unit {
                    pressure,
                    ..Default::default()
                };
                s.units.insert(unit.into(), unit_of);
            }
            s
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        let sel = at(&mut s, "Term");
        let lines = s.pane(sel, 80, 40).lines;
        let said = unstyled(&lines.join("\n")).into_owned();
        let cpu = said.lines().rfind(|l| l.starts_with("CPU")).unwrap();
        assert!(cpu.contains(" 40% ") && cpu.contains(" 21% "), "{said}");
        assert!(said.contains("memory      not measured"), "{said}");
        assert!(said.contains("the most any of its 2 groups waits"));
    }

    /// Lowering an app asks systemd about its units, and only where it can be
    /// undone.
    #[test]
    fn an_app_is_lowered_by_its_units() {
        let t0 = Instant::now();
        let world = |lowered| {
            let read = move || {
                let mut s = sample(t0, vec![proc(100, 1, &["term"])]);
                let unit = crate::collect::Unit {
                    lowered,
                    ..Default::default()
                };
                s.units.insert(crate::apps::tests::TERM.into(), unit);
                s
            };
            Tasks::reading(Box::new(read), 100, Names::default())
        };
        let last = |s: &Tasks| {
            let mut end = s.end(&term()).unwrap();
            end.rows().pop().unwrap().label
        };
        assert_eq!(last(&world(Some(false))), "lower its priority");
        assert_eq!(last(&world(Some(true))), "give its priority back");
        assert_eq!(last(&world(None)), "pause it");
        let mut s = world(Some(true));
        let sel = at(&mut s, "Term");
        assert!(s.pane(sel, 80, 40).lines.join("\n").contains(GIVES_WAY));
    }

    /// `[` goes back a reading and `]` toward now. What is on the screen stays
    /// while readings go on, and nothing can be ended from the past.
    #[test]
    fn the_screen_goes_back_in_time() {
        let mut s = screen(120);
        for _ in 0..3 {
            s.refresh();
        }
        let newest = s.now.at;
        let key = |s: &mut Tasks, c| {
            let sel = at(s, "Term");
            s.focus(sel);
            s.on_action(Action::Key(c), sel)
        };
        assert!(matches!(key(&mut s, ']'), Flow::Continue));
        assert!(matches!(key(&mut s, '['), Flow::Retarget));
        assert_eq!(newest.duration_since(s.now.at), Duration::from_secs(1));
        assert!(unstyled(&s.title()).starts_with("\u{25c2} 1 s ago: "));
        assert!(s.end(&term()).is_none());
        assert!(!s.footer().contains("x end") && s.footer().contains("[ ] back and forth"));

        // A new reading does not move what is shown.
        let shown = s.now.at;
        s.refresh();
        assert_eq!(s.now.at, shown);
        assert!(unstyled(&s.title()).starts_with("\u{25c2} 2 s ago: "));

        // Not past the first, and the first has no rates.
        for _ in 0..10 {
            key(&mut s, '[');
        }
        assert!(s.old.is_none());
        while s.back > 0 {
            key(&mut s, ']');
        }
        assert!(s.title().contains('\u{25cf}'));
        assert!(s.end(&term()).is_some());
    }

    #[test]
    fn only_so_much_is_kept() {
        let mut s = screen(120);
        for _ in 0..KEEP + 5 {
            s.refresh();
        }
        assert_eq!(s.past.len(), KEEP);
        // With all of them kept, what is shown still stays.
        s.rewind(5);
        let shown = s.now.at;
        s.refresh();
        assert_eq!((s.now.at, s.back), (shown, 6));
        s.rewind(KEEP * 2);
        assert_eq!(s.back, KEEP - 1);
        // The oldest kept has nothing before it to make a rate with.
        assert!(s.old.is_none());
    }

    /// A paused desktop answers no key, so nothing could let it go on.
    #[test]
    fn the_desktop_is_not_offered_a_pause() {
        let t0 = Instant::now();
        let read = move || {
            let mut shell = proc(42, 1, &["gnome-shell"]);
            shell.unit =
                "/user.slice/user-1.slice/user@1.service/session.slice/org.gnome.Shell@user.service"
                    .into();
            sample(t0, vec![shell, proc(100, 1, &["term"])])
        };
        let s = Tasks::reading(Box::new(read), 100, Names::default());
        let labels = |key: Key| {
            let mut end = s.end(&key).unwrap();
            end.rows().into_iter().map(|r| r.label).collect::<Vec<_>>()
        };
        assert!(labels(Key::Program((42, 42)))
            .iter()
            .all(|l| !l.starts_with("pause")));
        assert!(labels(term()).contains(&"pause it".to_string()));
    }

    /// Near its limit, or busy and slow, is said beside the verdict.
    #[test]
    fn heat_and_speed_are_said_beside_the_verdict() {
        let t0 = Instant::now();
        let mut turn = 0;
        let read = move || {
            turn += 1;
            let mut s = sample(
                t0 + Duration::from_secs(turn),
                vec![proc(100, 1, &["term"])],
            );
            (s.busy, s.ticks) = (turn * 90, turn * 100);
            s.heat = crate::heat::Heat {
                cpu: Some(97.0),
                cpu_limit: Some(100.0),
                mhz: Some(1200.0),
                max_mhz: Some(4800.0),
                throttled: vec![(
                    0,
                    crate::heat::Throttled {
                        times: turn * 3,
                        total: Some(Duration::from_millis(turn * 250)),
                    },
                )],
                fans: vec![crate::heat::Fan {
                    name: "Processor Fan".into(),
                    rpm: 2648,
                }],
                disks: vec![crate::heat::Drive {
                    name: "nvme0".into(),
                    celsius: 48.0,
                    limit: None,
                }],
                battery: Some(crate::heat::Battery {
                    draining: true,
                    watts: Some(12.34),
                    percent: Some(64.0),
                }),
            };
            s
        };
        let mut s = Tasks::reading(Box::new(read), 100, Names::default());
        assert!(s.headline().ends_with("CPU at 97 \u{b0}C, near its limit"));
        s.refresh();
        assert!(s.headline().ends_with(
            "near its limit \u{b7} CPU slowed itself for heat 3 times just now \u{b7} CPUs held to 1.2 of 4.8 GHz"
        ));
        s.rows();
        let pane = tui_core::width::unstyled(&s.pane(1, 100, 40).lines.join("\n")).into_owned();
        assert!(
            pane.contains("temperature 97 \u{b0}C of 100 \u{b0}C at most"),
            "{pane}"
        );
        assert!(
            pane.contains("slowed      6\u{d7} for heat since boot, 0.5 s in those over"),
            "{pane}"
        );
        assert!(
            pane.contains("fans        2648 rpm Processor Fan"),
            "{pane}"
        );
        assert!(pane.contains("nvme0       48 \u{b0}C"), "{pane}");
        assert!(pane.contains("battery     12.3 W drawn by the whole machine, 64% left"));
        let rows = s.rows();
        assert_eq!(
            rows[1].detail.as_deref(),
            Some("whole machine \u{b7} on battery, 12 W")
        );
    }

    /// Swap is said where there is some, and only there.
    #[test]
    fn what_was_moved_to_swap_is_said() {
        let mut used = Use {
            swap: Some(0),
            ..Use::default()
        };
        let said =
            |u: &Use| tui_core::width::unstyled(&use_lines(u, true, false).join("\n")).into_owned();
        assert!(!said(&used).contains("swapped"));
        used.swap = Some(700 << 20);
        assert!(said(&used).contains("swapped out 700M moved to swap to make room"));
    }

    #[test]
    fn sizes_and_long_lines_are_made_to_fit() {
        assert_eq!(bytes(0), "0");
        assert_eq!(bytes(1536 << 20), "1.5G");
        assert_eq!(wrap("abcdefghij", 8), ["abcdefgh", "ij"]);
    }
}

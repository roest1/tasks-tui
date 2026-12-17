//! The one screen: the verdict on top, apps on the left, the row's facts in
//! the pane.

use crate::apps::{group, App, Kind, Names, Process, Program, Use, DESKTOP, KERNEL, SYSTEM};
use crate::collect::{Id, Machine, Pressure, Proc, Sample, Wait};
use crate::end::End;
use crate::verdict::{judge, Verdict, SLOW, SOME, THINGS};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};
use tui_core::width::{pad, rpad, truncate, width};
use tui_core::{Action, Flow, Pane, Row, Screen, Tick};

const OFF: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[38;5;244m";
const RED: u8 = 203;
const YEL: u8 = 214;
const GRN: u8 = 150;
const GRY: u8 = 245;
const FAINT: u8 = 240;

/// Often enough to watch, seldom enough to read a number before it changes.
const EVERY: Duration = Duration::from_secs(2);

/// What a row is, and stays, while the list is sorted again around it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Nothing,
    Machine,
    App(String),
    Program(Id),
    Process(Id),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Cpu,
    Wait,
    Memory,
}

pub struct Tasks {
    read: Box<dyn FnMut() -> Sample>,
    hz: u64,
    names: Names,
    old: Option<Sample>,
    now: Sample,
    apps: Vec<App>,
    verdict: Verdict,
    sort: Sort,
    open: HashSet<Key>,
    /// The key of each row last handed out, and the one the cursor is on.
    shown: Vec<Key>,
    on: Key,
    due: Instant,
    /// False on a made-up machine, where nothing may be ended.
    real: bool,
}

impl Tasks {
    pub fn of_this_machine() -> Self {
        let machine = Machine::this();
        let hz = machine.hz;
        Self::reading(
            Box::new(move || machine.sample()),
            hz,
            Names::of_this_machine(),
        )
    }

    /// A made-up machine: the first sample from `dir/0`, every later one from
    /// `dir/1`, a second apart. For pictures and for `shots/golden`, because a
    /// real process list is full of names that are nobody else's business.
    pub fn of_a_world(dir: &Path) -> Self {
        let at =
            |turn: &str| Machine::at(&dir.join(turn).join("proc"), &dir.join(turn).join("cgroup"));
        let (first, later, start) = (at("0"), at("1"), Instant::now());
        let mut turn = 0;
        let read = move || {
            let mut s = if turn == 0 { &first } else { &later }.sample();
            s.at = start + Duration::from_secs(turn.min(1));
            turn += 1;
            s
        };
        let names = Names::in_dirs(vec![dir.join("applications")]);
        let mut tasks = Self::reading(Box::new(read), 100, names);
        // The two samples are all there is: a third would show a machine on
        // which nothing happens.
        tasks.real = false;
        tasks.refresh();
        tasks.due += Duration::from_secs(3600);
        tasks
    }

    pub fn reading(mut read: Box<dyn FnMut() -> Sample>, hz: u64, names: Names) -> Self {
        let now = read();
        let mut s = Self {
            read,
            hz,
            names,
            old: None,
            now,
            apps: Vec::new(),
            verdict: Verdict::Unknown,
            sort: Sort::Cpu,
            open: HashSet::new(),
            shown: Vec::new(),
            on: Key::Machine,
            // A rate needs two samples. The second comes as soon as it can say
            // anything, not a whole turn later.
            due: Instant::now() + Duration::from_millis(400),
            real: true,
        };
        s.arrange();
        s
    }

    fn refresh(&mut self) {
        let next = (self.read)();
        self.old = Some(std::mem::replace(&mut self.now, next));
        self.due = Instant::now() + EVERY;
        self.arrange();
    }

    fn arrange(&mut self) {
        self.apps = group(self.old.as_ref(), &self.now, self.hz, &mut self.names);
        self.verdict = judge(self.old.as_ref(), &self.now, &self.apps);
        self.order();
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
            };
            std::cmp::Reverse((first, memory))
        };
        self.apps
            .sort_by(|a, b| (rank(&a.used), &a.name).cmp(&(rank(&b.used), &b.name)));
        for app in &mut self.apps {
            app.programs.sort_by_key(|a| (rank(&a.used), a.main));
        }
    }

    fn cpu(&self) -> Option<f64> {
        let old = self.old.as_ref()?;
        let had = self.now.ticks.saturating_sub(old.ticks);
        let busy = self.now.busy.saturating_sub(old.busy);
        (had > 0).then(|| busy as f64 * 100.0 / had as f64)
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

    /// The row `key` is listed under.
    fn parent(&self, key: &Key) -> Option<Key> {
        let app = |id: Id| self.find_process(id).map(|(a, _)| Key::App(a.name.clone()));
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

    /// The question of ending what `key` is, or `None` where there is none.
    fn end(&self, key: &Key) -> Option<End> {
        let (app, name, mut procs): (&App, String, Vec<&Proc>) = match key {
            Key::Nothing | Key::Machine => return None,
            Key::App(name) => {
                let app = self.apps.iter().find(|a| &a.name == name)?;
                let all = app.programs.iter().flat_map(|p| &p.processes);
                (app, name.clone(), all.map(|q| &q.proc).collect())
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
        let pile = [SYSTEM, DESKTOP].contains(&app.name.as_str());
        if app.name == KERNEL || (pile && matches!(key, Key::App(_))) {
            return None;
        }
        let mut notes = Vec::new();
        let above = self.above_us();
        // Last, so that the rest have been told by the time we are gone.
        procs.sort_by_key(|p| above.contains(&p.id.0));
        if procs.iter().any(|p| above.contains(&p.id.0)) {
            notes.push("tasks is running in this, and closes with it.".into());
        }
        if app.name == DESKTOP {
            notes.push("This is part of your desktop: ending it can log you out.".into());
        } else if pile {
            notes.push("This is a service: systemd may start it again.".into());
        }
        Some(End::new(name, &procs, notes, self.real))
    }

    /// This process and everything it was started from.
    fn above_us(&self) -> HashSet<i32> {
        let parents: HashMap<i32, i32> = self.now.procs.iter().map(|p| (p.id.0, p.ppid)).collect();
        let mut above = HashSet::new();
        let mut at = std::process::id() as i32;
        while self.real && above.insert(at) {
            match parents.get(&at) {
                Some(&up) if up > 0 => at = up,
                _ => break,
            }
        }
        above
    }

    fn place(&self, key: &Key) -> Option<usize> {
        self.shown.iter().position(|k| k == key)
    }
}

/// CPU, waiting and memory, each as wide on every row, so they are columns.
fn columns(row: Row, used: &Use, known: bool) -> Row {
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
    row.badged(cpu, cpu_colour)
        .badged(wait, wait_colour)
        .badged(rpad(&bytes(used.memory), 6), GRY)
}

fn bytes(n: u64) -> String {
    const G: f64 = (1u64 << 30) as f64;
    const M: f64 = (1u64 << 20) as f64;
    match n as f64 {
        0.0 => "\u{2013}".into(),
        n if n >= G => format!("{:.1}G", n / G),
        n if n >= M => format!("{:.0}M", n / M),
        n => format!("{:.0}K", n / 1024.0),
    }
}

fn colour(index: u8, text: &str) -> String {
    format!("\x1b[38;5;{index}m{text}{OFF}")
}

/// `percent` of `cells`, to an eighth of a cell.
fn meter(percent: f64, cells: usize, index: u8) -> String {
    const PART: [&str; 8] = [
        "", "\u{258f}", "\u{258e}", "\u{258d}", "\u{258c}", "\u{258b}", "\u{258a}", "\u{2589}",
    ];
    let eighths = (percent.clamp(0.0, 100.0) / 100.0 * cells as f64 * 8.0).round() as usize;
    let full = "\u{2588}".repeat(eighths / 8) + PART[eighths % 8];
    let rest = "\u{00b7}".repeat(cells.saturating_sub(width(&full)));
    format!("{}{}", colour(index, &full), colour(FAINT, &rest))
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
                let index = match s10 {
                    n if n >= SLOW => RED,
                    n if n >= SOME => YEL,
                    _ => GRN,
                };
                format!(
                    "{}{} {:>4.0}%   {:>4.0}%   {:>4.0}%",
                    pad(t.word(), 12),
                    meter(s10 as f64, cells, index),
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

fn use_lines(used: &Use, known: bool) -> Vec<String> {
    let rate = |n: Option<f64>, unit: &str| match n {
        None => format!("{DIM}not measured{OFF}"),
        Some(_) if !known => format!("{DIM}measuring{OFF}"),
        Some(n) if unit == "%" => format!("{n:.0}%"),
        Some(n) if n < 1.0 => "none".into(),
        Some(n) => format!("{}/s", bytes(n as u64)),
    };
    vec![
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
            &format!("{} {DIM}of its own{OFF}", bytes(used.memory)),
        ),
        fact("disk", &rate(used.disk, "B")),
    ]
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
            Verdict::Waiting { .. } => YEL,
        };
        let line = truncate(&self.verdict.line(), terminal_cells().saturating_sub(3));
        format!("{} {BOLD}{line}", colour(index, "\u{25cf}"))
    }

    fn rows(&mut self) -> Vec<Row> {
        let known = self.old.is_some();
        let mut rows = Vec::new();
        let mut keys = Vec::new();
        let mut put = |key: Key, row: Row| {
            keys.push(key);
            rows.push(row);
        };

        let mut head = Row::leaf("app");
        head.selectable = false;
        let mark = |s: Sort| if s == self.sort { GRN } else { FAINT };
        put(
            Key::Nothing,
            head.badged(rpad("cpu", 5), mark(Sort::Cpu))
                .badged(rpad("wait", 5), mark(Sort::Wait))
                .badged(rpad("memory", 6), mark(Sort::Memory)),
        );
        let cpu = match self.cpu() {
            Some(n) => format!("{n:.0}%"),
            None => "\u{2013}".into(),
        };
        let used = self.now.memory_total - self.now.memory_available.min(self.now.memory_total);
        put(
            Key::Machine,
            Row::leaf(self.now.host.clone())
                .detail("whole machine")
                .badged(rpad(&cpu, 5), GRY)
                .badged(rpad("", 5), GRY)
                .badged(rpad(&bytes(used), 6), GRY),
        );
        put(Key::Nothing, Row::spacer());

        for app in &self.apps {
            let key = Key::App(app.name.clone());
            let open = self.open.contains(&key);
            let mut row = Row::leaf(app.name.clone());
            (row.group, row.expanded) = (true, open);
            put(key, columns(row, &app.used, known));
            if !open {
                continue;
            }
            // A lone program says what the app's own row just said.
            let lone = app.programs.len() == 1;
            for p in &app.programs {
                let key = Key::Program(p.main);
                let open = lone || self.open.contains(&key);
                if !lone {
                    let mut row = Row::leaf(p.label());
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
                    ];
                    let notes: Vec<String> = notes.into_iter().filter(|n| !n.is_empty()).collect();
                    if !notes.is_empty() {
                        row = row.detail(notes.join(" \u{b7} "));
                    }
                    put(key, columns(row, &p.used, known));
                }
                if !open {
                    continue;
                }
                for q in &p.processes {
                    let mut row = Row::leaf(crate::apps::name(&q.proc).0);
                    row.depth = if lone { 1 } else { 2 } + q.depth.min(6);
                    row = row.detail(q.proc.id.0.to_string());
                    put(Key::Process(q.proc.id), columns(row, &q.used, known));
                }
            }
        }
        self.shown = keys;
        rows
    }

    fn footer(&self) -> String {
        let by = match self.sort {
            Sort::Cpu => "cpu",
            Sort::Wait => "wait",
            Sort::Memory => "memory",
        };
        format!("enter open \u{b7} x end \u{b7} s sort: {by} \u{b7} / filter")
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
                out.extend(wrap_words(&self.verdict.line(), cells));
                out.push(String::new());
                out.extend(wait_lines(&self.now.pressure, cols));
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
                out.push(fact("processes", &self.now.procs.len().to_string()));
            }
            Key::App(name) => {
                let Some(app) = self.apps.iter().find(|a| &a.name == name) else {
                    return Pane::default();
                };
                out.push(format!("{BOLD}{name}{OFF}"));
                out.push(String::new());
                out.extend(use_lines(&app.used, known));
                let processes: usize = app.programs.iter().map(|p| p.processes.len()).sum();
                if app.programs.len() > 1 {
                    out.push(fact("programs", &app.programs.len().to_string()));
                }
                out.push(fact("processes", &processes.to_string()));
                // The kernel measures a control group, and this is one.
                if let [unit] = app.units.as_slice() {
                    if let Some(u) = self.now.units.get(unit) {
                        out.push(String::new());
                        out.extend(wait_lines(&u.pressure, cols));
                    }
                }
            }
            Key::Program(id) => {
                let Some((app, p)) = self.find_program(*id) else {
                    return Pane::default();
                };
                out.push(format!("{BOLD}{}{OFF} {DIM}in {}{OFF}", p.name, app.name));
                out.push(String::new());
                out.extend(use_lines(&p.used, known));
                out.push(fact("processes", &p.processes.len().to_string()));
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
                out.extend(use_lines(&q.used, known));
                out.push(String::new());
                out.extend(self.about(q, cells));
            }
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
            Action::Activate if self.open.contains(&key) => {
                self.open.remove(&key);
                Flow::Dirty
            }
            Action::Activate | Action::Open if self.opens(&key) && !self.open.contains(&key) => {
                self.open.insert(key);
                Flow::Dirty
            }
            Action::Close if self.open.remove(&key) => Flow::Dirty,
            // `h` on something inside closes what it is inside of.
            Action::Close => match self.parent(&key) {
                Some(up) => {
                    self.open.remove(&up);
                    self.on = up;
                    Flow::Retarget
                }
                None => Flow::Continue,
            },
            Action::Key('x') => match self.end(&key) {
                Some(end) => Flow::Push(Box::new(end)),
                None => Flow::Continue,
            },
            Action::Key('s') => {
                self.sort = match self.sort {
                    Sort::Cpu => Sort::Wait,
                    Sort::Wait => Sort::Memory,
                    Sort::Memory => Sort::Cpu,
                };
                self.order();
                Flow::Retarget
            }
            _ => Flow::Continue,
        }
    }

    fn focus(&mut self, sel: usize) {
        if let Some(key) = self.shown.get(sel) {
            self.on = key.clone();
        }
    }

    /// The cursor stays on what it was on, wherever that has moved to, and only
    /// a row that did move costs a `Retarget`, which scrolls the pane to its
    /// top.
    fn tick(&mut self) -> Tick {
        let now = Instant::now();
        if now < self.due {
            return Tick::Wake(self.due - now);
        }
        let was = self.place(&self.on);
        self.refresh();
        self.rows();
        if self.place(&self.on) == was {
            Tick::Changed
        } else {
            Tick::Retarget
        }
    }

    fn initial_sel(&self) -> usize {
        self.place(&self.on).unwrap_or(1)
    }
}

impl Tasks {
    fn about(&self, q: &Process, cells: usize) -> Vec<String> {
        let p = &q.proc;
        let mut out = vec![fact("pid", &p.id.0.to_string())];
        if let Some(tty) = &p.tty {
            out.push(fact("terminal", tty));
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
        assert_eq!(s.on, Key::App("Term".into()));
        assert!(s.rows().iter().all(|r| !r.label.starts_with("beta")));
    }

    /// The list sorts itself every turn, and a cursor that kept its NUMBER
    /// would be on another program each time.
    #[test]
    fn the_cursor_follows_what_it_is_on() {
        let mut s = screen(120);
        press(&mut s, Action::Open, "Term");
        let was = at(&mut s, "beta");
        s.focus(was);
        s.due = Instant::now();
        assert!(matches!(s.tick(), Tick::Retarget));
        let now = at(&mut s, "beta");
        assert_ne!(was, now);
        assert_eq!(s.initial_sel(), now);
        s.due = Instant::now();
        assert!(matches!(s.tick(), Tick::Changed));
        assert!(matches!(s.tick(), Tick::Wake(_)));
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
        assert!(pane(&s, Key::App("Term".into()))
            .unwrap()
            .contains("ends 5"));
        let service = pane(&s, Key::Process((300, 300))).unwrap();
        assert!(service.contains("log you out"), "{service}");
        for none in [DESKTOP, KERNEL] {
            assert_eq!(pane(&s, Key::App(none.into())), None);
        }
        assert_eq!(pane(&s, Key::Machine), None);
        let sel = s.rows().iter().position(|r| r.label == "Term").unwrap();
        assert!(matches!(s.on_action(Action::Key('x'), sel), Flow::Push(_)));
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

    #[test]
    fn a_meter_is_as_wide_as_it_was_told() {
        for percent in [0.0, 1.0, 33.3, 99.9, 100.0, 250.0] {
            let m = meter(percent, 10, GRN);
            assert_eq!(width(&tui_core::width::unstyled(&m)), 10, "{percent}");
        }
        assert_eq!(bytes(1536 << 20), "1.5G");
        assert_eq!(wrap("abcdefghij", 8), ["abcdefgh", "ij"]);
    }
}

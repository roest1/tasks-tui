//! One line: is it slow, what is it waiting for, and who is hit.
//!
//! The measure is the kernel's own pressure: the share of time in which
//! something was ready to go on and could not. High CPU use is not slowness. A
//! build that keeps every core busy while nothing waits is a machine doing its
//! job.
//!
//! It names who WAITS, and beside that who uses the most. It never says that
//! one caused the other, because nothing read here can show that.

use crate::apps::{disk_rate, name, App, Process, Program};
use crate::collect::{Pressure, Sample, Wait};
use crate::gpu::Gpu;
use std::collections::HashMap;

/// The share of the last ten seconds that is worth a word, and the share that
/// a person would call slow. A quiet laptop was seen at 11 for a moment, with
/// its CPUs 5% busy.
pub const SOME: f32 = 5.0;
pub const SLOW: f32 = 20.0;
/// A card this busy is what a program on it is waiting for.
const FULL: f64 = 90.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    Cpu,
    Memory,
    Disk,
}

pub const THINGS: [Thing; 3] = [Thing::Cpu, Thing::Memory, Thing::Disk];

impl Thing {
    pub fn word(self) -> &'static str {
        match self {
            Thing::Cpu => "CPU",
            Thing::Memory => "memory",
            Thing::Disk => "disk",
        }
    }

    pub fn of(self, p: &Pressure) -> Option<Wait> {
        match self {
            Thing::Cpu => p.cpu,
            Thing::Memory => p.memory,
            Thing::Disk => p.io,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// The kernel does not measure pressure here.
    Unknown,
    Fine,
    Waiting {
        thing: Thing,
        percent: f32,
        /// Who waited the most.
        hit: Option<String>,
        /// Who is using the most of it.
        most: Option<String>,
    },
    /// A card is full. Pressure does not cover them: a program that waits for
    /// one is, to the kernel, asleep.
    Gpu {
        card: String,
        percent: f64,
        /// What it is busy with, where that is not drawing or computing.
        doing: Option<&'static str>,
        most: Option<String>,
        /// Nothing waits for anything else, as far as was measured.
        known: bool,
    },
}

pub fn judge(old: Option<&Sample>, new: &Sample, apps: &[App]) -> Verdict {
    let worst = THINGS
        .iter()
        .filter_map(|&t| t.of(&new.pressure).map(|w| (t, w.s10)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let Some((thing, percent)) = worst else {
        return full_card(new, apps, false).unwrap_or(Verdict::Unknown);
    };
    if percent < SOME {
        return full_card(new, apps, true).unwrap_or(Verdict::Fine);
    }
    Verdict::Waiting {
        thing,
        percent,
        hit: hit(new, apps, thing),
        most: most(old, new, apps, thing),
    }
}

fn full_card(new: &Sample, apps: &[App], known: bool) -> Option<Verdict> {
    let load = |g: &Gpu| g.load.unwrap_or(0.0);
    let full = new.gpus.iter().filter(|g| load(g) >= FULL);
    let card = full.max_by(|a, b| load(a).total_cmp(&load(b)))?;
    let programs = apps
        .iter()
        .flat_map(|a| a.programs.iter().map(move |p| (a, p)));
    let load_of = |q: &Process| {
        let mine = card.users.iter().filter(|u| u.pid == q.proc.id.0);
        mine.filter_map(|u| u.load).sum::<f64>()
    };
    let on_it = |p: &Program| p.processes.iter().map(load_of).sum();
    Some(Verdict::Gpu {
        card: card.name.clone(),
        percent: load(card),
        doing: card.engine.doing(),
        most: top(programs.map(|(a, p)| (within(a, &busiest(p, load_of)), on_it(p)))),
        known,
    })
}

/// The app, or the one service of a pile of them, that waited the most.
fn hit(new: &Sample, apps: &[App], thing: Thing) -> Option<String> {
    top(apps
        .iter()
        .flat_map(|a| a.units.iter().map(move |u| (a, u)))
        .filter_map(|(a, u)| {
            let wait = thing.of(&new.units.get(u)?.pressure)?;
            Some((called(a, u), wait.s10 as f64))
        }))
}

fn within(app: &App, name: &str) -> String {
    match app.name.starts_with(name) {
        true => app.name.clone(),
        false => format!("{name} ({})", app.name),
    }
}

fn most(old: Option<&Sample>, new: &Sample, apps: &[App], thing: Thing) -> Option<String> {
    let programs = apps
        .iter()
        .flat_map(|a| a.programs.iter().map(move |p| (a, p)));
    match thing {
        Thing::Cpu => {
            top(programs.map(|(a, p)| (within(a, &busiest(p, |q| q.used.cpu)), p.used.cpu)))
        }
        Thing::Memory => top(programs.map(|(a, p)| (within(a, &p.name), p.used.memory as f64))),
        // By control group: another user's processes hide their own disk use.
        Thing::Disk => top(apps
            .iter()
            .flat_map(|a| a.units.iter().map(move |u| (a, u)))
            .filter_map(|(a, u)| Some((called(a, u), disk_rate(old, new, u)?)))),
    }
}

/// What the kernel ended for want of memory between two samples, by what it
/// was in, and how many. `None` for what it was in that is gone with it: the
/// machine's count says how many more there were.
///
/// Whose memory ran out is not said. That is a cause, and nothing here shows it.
pub fn killed(old: Option<&Sample>, new: &Sample, apps: &[App]) -> Vec<(Option<String>, u64)> {
    let Some(old) = old else {
        return Vec::new();
    };
    let mut by_name: Vec<(Option<String>, u64)> = Vec::new();
    let mut add = |name: Option<String>, n: u64| match by_name.iter_mut().find(|k| k.0 == name) {
        Some(k) => k.1 += n,
        None => by_name.push((name, n)),
    };
    let mut told = 0;
    for (app, unit) in apps
        .iter()
        .flat_map(|a| a.units.iter().map(move |u| (a, u)))
    {
        let Some(now) = new.units.get(unit).and_then(|u| u.killed) else {
            continue;
        };
        // A group not seen before may have counted for long before: what it
        // counted is not news. The machine's count still is.
        let Some(was) = old.units.get(unit).and_then(|u| u.killed) else {
            continue;
        };
        if now > was {
            add(Some(called(app, unit)), now - was);
            told += now - was;
        }
    }
    if let (Some(was), Some(now)) = (old.killed, new.killed) {
        if now.saturating_sub(was) > told {
            add(None, now - was - told);
        }
    }
    by_name
}

/// The program, or the helper doing most of its work: a build that an editor
/// or an agent started is the build's doing, and the row it is in is not.
pub fn busiest(p: &Program, of: impl Fn(&Process) -> f64) -> String {
    let mut by_name: HashMap<String, f64> = HashMap::new();
    for q in &p.processes {
        *by_name.entry(name(&q.proc).0).or_default() += of(q);
    }
    let all: f64 = by_name.values().sum();
    let most = by_name.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
    match most {
        Some((helper, its)) if helper != p.name && its > all / 2.0 => {
            format!("{helper}, run by {}", p.name)
        }
        _ => p.name.clone(),
    }
}

/// What a control group is called on screen.
fn called(app: &App, unit: &str) -> String {
    let services = [crate::apps::SYSTEM, crate::apps::DESKTOP].contains(&app.name.as_str());
    let program = app
        .programs
        .iter()
        .find(|p| p.processes.iter().any(|q| q.proc.unit == unit));
    match program.filter(|_| services) {
        Some(p) => p.name.clone(),
        None => app.name.clone(),
    }
}

/// The name with the most, if any has more than nothing.
fn top(all: impl Iterator<Item = (String, f64)>) -> Option<String> {
    all.filter(|(_, n)| *n > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(name, _)| name)
}

impl Verdict {
    pub fn line(&self) -> String {
        match self {
            Verdict::Unknown => "This kernel does not measure waiting, so there is no verdict \
                                 (psi=1 on its command line turns it on)"
                .into(),
            Verdict::Gpu {
                card,
                percent,
                doing,
                most,
                known,
            } => {
                let but = if *known {
                    "Nothing is waiting, but "
                } else {
                    ""
                };
                let mut s = format!("{but}{card} is {percent:.0}% busy");
                if let Some(doing) = doing {
                    s += &format!(" {doing}");
                }
                if let Some(most) = most {
                    s += &format!(" \u{b7} using most: {most}");
                }
                s
            }
            Verdict::Fine => "Not slow: almost nothing is waiting".into(),
            Verdict::Waiting {
                thing,
                percent,
                hit,
                most,
            } => {
                let how = match *percent >= SLOW {
                    true => "Slow: waiting",
                    false => "Some waiting",
                };
                let mut s = format!(
                    "{how} for {} {percent:.0}% of the last 10 seconds",
                    thing.word()
                );
                if let Some(hit) = hit {
                    s += &format!(" \u{b7} waiting most: {hit}");
                }
                if let Some(most) = most {
                    s += &format!(" \u{b7} using most: {most}");
                }
                s
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::tests::{on, proc, sample, TERM};
    use crate::apps::{group, Names};
    use crate::collect::Unit;
    use std::time::{Duration, Instant};

    const WEB: &str =
        "/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-web-200.scope";
    const DB: &str = "/system.slice/db.service";

    fn wait(s10: f32) -> Option<Wait> {
        Some(Wait {
            s10,
            ..Wait::default()
        })
    }

    /// A build in a terminal, a browser that is made to wait, a database.
    fn world(machine: Pressure, web: Pressure) -> (Sample, Sample) {
        let t0 = Instant::now();
        let make = |at, ticks: u64, disk: u64| {
            let mut build = on(proc(111, 110, &["cargo"]), "pts/0", "/src/app");
            build.ticks = ticks;
            let mut tab = proc(200, 1, &["web"]);
            (tab.unit, tab.memory) = (WEB.into(), 9000);
            let mut db = proc(300, 1, &["db"]);
            db.unit = DB.into();
            let shell = on(proc(110, 100, &["bash"]), "pts/0", "/src/app");
            let mut s = sample(at, vec![proc(100, 1, &["term"]), shell, build, tab, db]);
            s.pressure = machine;
            let unit = |pressure, disk| Unit {
                pressure,
                disk: Some(disk),
                ..Unit::default()
            };
            s.units.insert(TERM.into(), unit(Pressure::default(), 0));
            s.units.insert(WEB.into(), unit(web, 10));
            s.units.insert(DB.into(), unit(Pressure::default(), disk));
            s
        };
        (make(t0, 0, 0), make(t0 + Duration::from_secs(1), 390, 5000))
    }

    fn line(machine: Pressure, web: Pressure) -> String {
        let (a, b) = world(machine, web);
        let apps = group(Some(&a), &b, 100, &mut Names::default());
        judge(Some(&a), &b, &apps).line()
    }

    #[test]
    fn a_busy_machine_nothing_waits_on_is_not_slow() {
        let quiet = Pressure {
            cpu: wait(4.9),
            memory: wait(0.0),
            io: wait(1.0),
        };
        assert_eq!(
            line(quiet, Pressure::default()),
            "Not slow: almost nothing is waiting"
        );
    }

    #[test]
    fn it_names_who_waits_and_the_program_using_the_most() {
        let p = Pressure {
            cpu: wait(34.0),
            memory: wait(0.0),
            io: wait(6.0),
        };
        assert_eq!(
            line(p, p),
            "Slow: waiting for CPU 34% of the last 10 seconds \
             \u{b7} waiting most: web \u{b7} using most: cargo (Term)"
        );
    }

    #[test]
    fn a_helper_doing_the_work_is_named_with_who_ran_it() {
        let t = Instant::now();
        let world = |at, ticks| {
            let mut job = proc(112, 111, &["rustc"]);
            job.ticks = ticks;
            let agent = on(proc(111, 100, &["claude"]), "pts/0", "/src");
            sample(at, vec![proc(100, 1, &["term"]), agent, job])
        };
        let (a, mut b) = (world(t, 0), world(t + Duration::from_secs(1), 300));
        b.pressure.cpu = wait(7.0);
        let apps = group(Some(&a), &b, 100, &mut Names::default());
        assert_eq!(
            judge(Some(&a), &b, &apps).line(),
            "Some waiting for CPU 7% of the last 10 seconds \
             \u{b7} using most: rustc, run by claude (Term)"
        );
    }

    /// A service is named, and not the pile it is listed under.
    #[test]
    fn disk_use_is_told_by_service() {
        let p = Pressure {
            cpu: wait(0.0),
            memory: wait(0.0),
            io: wait(50.0),
        };
        assert_eq!(
            line(p, p),
            "Slow: waiting for disk 50% of the last 10 seconds \
             \u{b7} waiting most: web \u{b7} using most: db"
        );
    }

    #[test]
    fn a_full_card_is_said_when_nothing_else_is_short() {
        use crate::gpu::User;
        let say = |cpu: Option<Wait>, load: f64| {
            let p = Pressure {
                cpu,
                ..Pressure::default()
            };
            let (a, mut b) = world(p, p);
            b.gpus = vec![Gpu {
                name: "Card".into(),
                load: Some(load),
                users: vec![User {
                    pid: 111,
                    load: Some(load),
                    memory: None,
                }],
                ..Gpu::default()
            }];
            let apps = group(Some(&a), &b, 100, &mut Names::default());
            judge(Some(&a), &b, &apps).line()
        };
        let full = "Card is 97% busy \u{b7} using most: cargo (Term)";
        assert_eq!(
            say(wait(1.0), 97.0),
            format!("Nothing is waiting, but {full}")
        );
        assert_eq!(say(None, 97.0), full);
        assert!(say(wait(1.0), 50.0).starts_with("Not slow"));
        assert!(say(wait(40.0), 97.0).starts_with("Slow: waiting for CPU"));
        let encoding = Verdict::Gpu {
            card: "Card".into(),
            percent: 100.0,
            doing: crate::gpu::Engine::Encode.doing(),
            most: None,
            known: false,
        };
        assert_eq!(encoding.line(), "Card is 100% busy encoding video");
    }

    #[test]
    fn what_the_kernel_ended_for_memory_is_told_by_what_it_was_in() {
        let (mut a, mut b) = world(Pressure::default(), Pressure::default());
        let set = |s: &mut Sample, unit: &str, n| s.units.get_mut(unit).unwrap().killed = n;
        set(&mut a, WEB, Some(1));
        set(&mut b, WEB, Some(3));
        set(&mut a, DB, Some(0));
        set(&mut b, DB, Some(1));
        // Seen for the first time: whenever its kills were, they are not news.
        a.units.remove(TERM);
        set(&mut b, TERM, Some(5));
        (a.killed, b.killed) = (Some(10), Some(14));
        let apps = group(Some(&a), &b, 100, &mut Names::default());
        let mut got = killed(Some(&a), &b, &apps);
        got.sort();
        assert_eq!(
            got,
            [(None, 1), (Some("db".into()), 1), (Some("web".into()), 2)]
        );
        assert!(killed(None, &b, &apps).is_empty());
        // Not counted is not none.
        (a.killed, b.killed) = (None, None);
        set(&mut b, WEB, Some(1));
        set(&mut b, DB, None);
        assert!(killed(Some(&a), &b, &apps).is_empty());
    }

    #[test]
    fn a_kernel_that_does_not_measure_gets_no_verdict() {
        let none = Pressure::default();
        assert!(line(none, none).starts_with("This kernel does not measure"));
    }
}

//! Ending a program: what would be ended, the two ways to do it, the two ways
//! to put up with it instead, and whether it went.
//!
//! Nothing is sent until a row is picked, and the row it opens on does nothing.
//! What is sent goes through a pidfd, which is a handle on the process and not
//! on its number: a pid that was reused while the question was on the screen
//! cannot be hit by the answer.
//!
//! A priority has no pidfd call. It is set by number, between two looks through
//! the handle that find the process alive: alive before and after, the number
//! was its own in between.

use crate::collect::{Id, Proc};
use crate::draw::{colour, BOLD, DIM, OFF, YEL};
use procfs_core::process::Stat;
use procfs_core::FromRead;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};
use tui_core::{Action, Flow, Pane, Row, Screen, Tick};

/// How long a program may take over closing before it is worth saying so.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    /// Somebody else's: the kernel said no before anything was sent.
    NotOurs,
    Gone,
}

struct Target {
    id: Id,
    name: String,
    state: State,
    /// Inside the kernel (`D`) when last looked at: a signal waits for it to
    /// come out, which most do at once.
    inside: bool,
    /// It was standing still in there when the question was asked.
    stuck: bool,
    /// Stopped (`T`), by a pause from here or anywhere else.
    paused: bool,
    nice: i64,
    /// `None` for one that had already gone, and on a made-up machine.
    fd: Option<OwnedFd>,
}

impl Target {
    fn open(p: &Proc) -> Self {
        let mut t = Self {
            id: p.id,
            name: crate::apps::name(p).0,
            state: State::Gone,
            inside: p.state == 'D',
            stuck: p.stuck(),
            paused: p.state == 'T',
            nice: p.nice,
            fd: pidfd(p.id.0).ok(),
        };
        // Looked at after the handle was taken: whatever has the number now is
        // what the handle is on.
        let start = Stat::from_file(format!("/proc/{}/stat", p.id.0)).map(|s| s.starttime);
        if start.ok() != Some(p.id.1) {
            t.fd = None;
        }
        if let Some(fd) = &t.fd {
            t.state = match send(fd, 0) {
                Ok(()) => State::Running,
                Err(e) if e.raw_os_error() == Some(libc::EPERM) => State::NotOurs,
                Err(_) => State::Gone,
            };
        }
        t
    }

    fn pretend(p: &Proc) -> Self {
        Self {
            id: p.id,
            name: crate::apps::name(p).0,
            state: if theirs(p, false) {
                State::NotOurs
            } else {
                State::Running
            },
            inside: p.state == 'D',
            stuck: p.stuck(),
            paused: p.state == 'T',
            nice: p.nice,
            fd: None,
        }
    }

    /// Kept inside the kernel: since before it was asked, or for as long as a
    /// program may take over closing (`late`).
    fn held(&self, late: bool) -> bool {
        self.inside && (self.stuck || late)
    }

    /// A pidfd can be read from once its process has ended.
    fn look(&mut self) {
        if let (State::Running, Some(fd)) = (self.state, &self.fd) {
            let mut poll = libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            if unsafe { libc::poll(&mut poll, 1, 0) } > 0 {
                self.state = State::Gone;
                return;
            }
            if let Ok(s) = Stat::from_file(format!("/proc/{}/stat", self.id.0)) {
                (self.inside, self.paused, self.nice) = (s.state == 'D', s.state == 'T', s.nice);
            }
        }
    }

    fn alive(&self) -> bool {
        let Some(fd) = &self.fd else {
            return false;
        };
        let mut poll = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut poll, 1, 0) == 0 }
    }

    /// Every thread of it to `LOWEST`, which is what a nice value is set on.
    /// Whether any was.
    fn lower(&self) -> bool {
        if !self.alive() {
            return false;
        }
        let tasks = format!("/proc/{}/task", self.id.0);
        let Ok(dir) = std::fs::read_dir(&tasks) else {
            return false;
        };
        let mut any = false;
        for tid in dir
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        {
            let ours = || std::path::Path::new(&format!("{tasks}/{tid}")).exists();
            // A thread's number is its own from before to after: it cannot
            // leave its process and come back.
            if ours() {
                let set = unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, LOWEST as i32) };
                any |= set == 0 && ours();
            }
        }
        any && self.alive()
    }
}

/// The lowest priority there is. Anyone may lower their own, and only root may
/// raise one again.
const LOWEST: i64 = 19;

/// What the rows of the question do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Nothing,
    Ask,
    Force,
    Pause,
    GoOn,
    Lower,
}

fn pidfd(pid: i32) -> io::Result<OwnedFd> {
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn send(fd: &OwnedFd, signal: i32) -> io::Result<()> {
    let none = std::ptr::null::<libc::siginfo_t>();
    let sent =
        unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), signal, none, 0) };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Whether the kernel would refuse to let us end it. It is asked, with the
/// signal that does nothing, because the answer is not only in whose process it
/// is: root may end anybody's. On a made-up machine, whose pids are not these,
/// somebody else's is one that hides its disk use.
pub fn theirs(p: &Proc, real: bool) -> bool {
    if !real {
        return p.disk.is_none();
    }
    let asked = pidfd(p.id.0).and_then(|fd| send(&fd, 0));
    asked.is_err_and(|e| e.raw_os_error() == Some(libc::EPERM))
}

pub struct End {
    name: String,
    targets: Vec<Target>,
    notes: Vec<String>,
    /// When the last thing was done, and what.
    sent: Option<(Instant, Choice)>,
    /// Said that it is taking long.
    late: bool,
    real: bool,
    /// Whether pausing is offered: not for what `tasks` is drawn by, or the
    /// desktop, which nobody could then get back to.
    pausable: bool,
    /// The rows as last listed.
    choices: Vec<Choice>,
}

impl End {
    /// `procs` in the order they are to be told. `real` is false on a made-up
    /// machine, whose pids may well be somebody's here.
    pub fn new(name: String, procs: &[&Proc], notes: Vec<String>, real: bool) -> Self {
        let open = if real { Target::open } else { Target::pretend };
        let mut end = Self {
            name,
            targets: procs.iter().map(|p| open(p)).collect(),
            notes,
            sent: None,
            late: false,
            real,
            pausable: true,
            choices: Vec::new(),
        };
        end.choices = end.choices();
        end
    }

    /// Without the rows that pause and let go on.
    pub fn unpausable(mut self) -> Self {
        self.pausable = false;
        self.choices = self.choices();
        self
    }

    fn running(&self) -> impl Iterator<Item = &Target> {
        self.targets.iter().filter(|t| t.state == State::Running)
    }

    /// What can be done. The first row does nothing, and after a pause or a
    /// lowering there is nothing left to ask.
    fn choices(&self) -> Vec<Choice> {
        let settled = matches!(
            self.sent,
            Some((_, Choice::Pause | Choice::GoOn | Choice::Lower))
        );
        if self.count(State::Running) == 0 || settled {
            return vec![Choice::Nothing];
        }
        let mut out = vec![Choice::Nothing, Choice::Ask, Choice::Force];
        if self.pausable {
            out.push(match self.running().all(|t| t.paused) {
                true => Choice::GoOn,
                false => Choice::Pause,
            });
        }
        if self.running().any(|t| t.nice < LOWEST) {
            out.push(Choice::Lower);
        }
        out
    }

    fn count(&self, state: State) -> usize {
        self.targets.iter().filter(|t| t.state == state).count()
    }

    fn signal(&mut self, signal: i32) {
        let did = match signal {
            libc::SIGTERM => Choice::Ask,
            libc::SIGSTOP => Choice::Pause,
            libc::SIGCONT => Choice::GoOn,
            _ => Choice::Force,
        };
        let ends = matches!(did, Choice::Ask | Choice::Force);
        for t in self
            .targets
            .iter_mut()
            .filter(|t| t.state == State::Running)
        {
            match &t.fd {
                Some(fd) => {
                    let _ = send(fd, signal);
                    // A paused process hears a request to close only once it
                    // goes on. A kill it hears either way.
                    if did == Choice::Ask && t.paused {
                        let _ = send(fd, libc::SIGCONT);
                    }
                }
                // Nothing is sent on a made-up machine. What would have
                // happened is pretended.
                None if !self.real && ends => t.state = State::Gone,
                None if !self.real => t.paused = did == Choice::Pause,
                None => {}
            }
        }
        // A pause takes hold at once. One that is stuck in the kernel takes
        // it when it comes out.
        if !ends && self.real {
            std::thread::sleep(Duration::from_millis(20));
            self.targets.iter_mut().for_each(Target::look);
        }
        self.sent = Some((Instant::now(), did));
        self.late = false;
    }

    fn lower(&mut self) {
        let real = self.real;
        for t in self
            .targets
            .iter_mut()
            .filter(|t| t.state == State::Running)
        {
            if !real || t.lower() {
                t.nice = LOWEST;
            }
        }
        self.sent = Some((Instant::now(), Choice::Lower));
    }
}

impl Screen for End {
    fn title(&self) -> String {
        format!("End {}?", self.name)
    }

    /// "It" is the program, however many processes it has.
    fn rows(&mut self) -> Vec<Row> {
        self.choices = self.choices();
        self.choices
            .iter()
            .map(|c| match c {
                Choice::Nothing if self.choices.len() == 1 => Row::leaf("back"),
                Choice::Nothing => Row::leaf("leave it running"),
                Choice::Ask => Row::leaf("ask it to close").detail("it can save first"),
                Choice::Force => Row::leaf("force it to stop").detail("unsaved work is lost"),
                Choice::Pause => Row::leaf("pause it").detail("it waits, holding its memory"),
                Choice::GoOn => Row::leaf("let it go on").detail("it was paused"),
                Choice::Lower => {
                    Row::leaf("lower its priority").detail("it runs when nothing else wants to")
                }
            })
            .collect()
    }

    fn footer(&self) -> String {
        "enter does what the row says".into()
    }

    fn pane(&mut self, _sel: usize, _cols: u16, _rows: u16) -> Pane {
        let mut out = Vec::new();
        let running = self.count(State::Running);
        let theirs = self.count(State::NotOurs);
        let gone = self.count(State::Gone);
        let did = self.sent.map(|(_, d)| d);
        let paused = self.running().filter(|t| t.paused).count();
        let lowered = self.running().filter(|t| t.nice >= LOWEST).count();
        out.push(match (did, running) {
            (Some(Choice::Pause), _) => format!("{BOLD}Paused {paused} of {running}.{OFF}"),
            (Some(Choice::GoOn), _) => format!("{BOLD}Going on.{OFF}"),
            (Some(Choice::Lower), _) => format!("{BOLD}Lowered {lowered} of {running}.{OFF}"),
            (Some(_), 0) => format!("{BOLD}Ended.{OFF}"),
            (Some(_), n) => format!("{BOLD}{gone} gone, {n} still running.{OFF}"),
            (None, 0) if theirs > 0 => format!("{BOLD}Not yours to end.{OFF}"),
            (None, 0) => format!("{BOLD}Already gone.{OFF}"),
            (None, 1) => format!("{BOLD}This ends 1 process.{OFF}"),
            (None, n) => format!("{BOLD}This ends {n} processes.{OFF}"),
        });
        out.push(String::new());
        if theirs > 0 {
            out.push(colour(
                YEL,
                &format!("{theirs} belong to root or another user, and stay."),
            ));
        }
        if did.is_none() {
            out.extend(self.notes.iter().map(|n| colour(YEL, n)));
        }
        let stuck = self.running().any(|t| t.held(self.late));
        match did {
            Some(Choice::Pause) => out.push(colour(
                YEL,
                "x on it again lets it go on. Until then it answers nothing.",
            )),
            Some(Choice::Lower) => {
                out.push(colour(YEL, "It stays lowered: raising it back needs root."))
            }
            Some(Choice::Ask | Choice::Force) if stuck => out.push(colour(
                YEL,
                "Inside the kernel: it ends when it comes out, which may be never.",
            )),
            Some(Choice::Ask) if self.late && running > 0 => out.push(colour(
                YEL,
                "It was asked and has not closed. It may be waiting for an answer.",
            )),
            _ => {}
        }
        if out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
        for t in &self.targets {
            let mut state: Vec<&str> = Vec::new();
            match t.state {
                State::Running if t.held(self.late) => state.push("in the kernel"),
                State::Running if t.paused => state.push("paused"),
                State::Running => {}
                State::NotOurs => state.push("not yours"),
                State::Gone => state.push("gone"),
            }
            if t.state == State::Running && t.nice > 0 {
                state.push("lowered");
            }
            out.push(format!(
                "{} {DIM}{}  {}{OFF}",
                t.name,
                t.id.0,
                state.join(", ")
            ));
        }
        Pane {
            image: None,
            lines: out,
        }
    }

    fn on_action(&mut self, action: Action, sel: usize) -> Flow {
        if action != Action::Activate {
            return Flow::Continue;
        }
        match self.choices.get(sel).copied().unwrap_or(Choice::Nothing) {
            Choice::Nothing => return Flow::Pop,
            Choice::Ask => self.signal(libc::SIGTERM),
            Choice::Force => self.signal(libc::SIGKILL),
            Choice::Pause => self.signal(libc::SIGSTOP),
            Choice::GoOn => self.signal(libc::SIGCONT),
            Choice::Lower => self.lower(),
        }
        match self.choices() == self.choices {
            true => Flow::Dirty,
            // Done, and nothing is left to ask but `back`.
            false => Flow::Retarget,
        }
    }

    fn tick(&mut self) -> Tick {
        let Some((at, did)) = self.sent else {
            return Tick::Idle;
        };
        if !matches!(did, Choice::Ask | Choice::Force) {
            return Tick::Idle;
        }
        let was = self.count(State::Running);
        self.targets.iter_mut().for_each(Target::look);
        let now = self.count(State::Running);
        let late = now > 0 && at.elapsed() > PATIENCE;
        if now != was || late != self.late {
            self.late = late;
            // With the last one gone the rows are other rows.
            return if now == 0 {
                Tick::Retarget
            } else {
                Tick::Changed
            };
        }
        match now {
            0 => Tick::Idle,
            _ => Tick::Wake(Duration::from_millis(100)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::Machine;
    use std::process::{Child, Command, Stdio};

    /// Every caller waits for what it was given.
    #[allow(clippy::zombie_processes)]
    fn started(program: &str, args: &[&str]) -> (Child, Proc) {
        let child = Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        // Until it has become the program, it is still a copy of this one.
        for _ in 0..200 {
            let s = Machine::this().sample();
            let found = s.procs.into_iter().find(|p| p.id.0 == pid);
            if let Some(p) = found.filter(|p| p.comm == program) {
                return (child, p);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{program} did not start");
    }

    fn until_gone(end: &mut End) {
        for _ in 0..200 {
            end.tick();
            if end.count(State::Running) == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("still running");
    }

    #[test]
    fn the_kernel_is_asked_whose_a_process_is() {
        let (mut child, ours) = started("sleep", &["60"]);
        assert!(!theirs(&ours, true));
        child.kill().unwrap();
        child.wait().unwrap();
        // Gone is not somebody else's.
        assert!(!theirs(&ours, true));
        // Nobody but root may end the first process.
        if unsafe { libc::geteuid() } != 0 {
            let procs = Machine::this().sample().procs;
            assert!(theirs(procs.iter().find(|p| p.id.0 == 1).unwrap(), true));
        }
    }

    fn pane(end: &mut End) -> String {
        end.pane(0, 80, 30).lines.join("\n")
    }

    #[test]
    fn it_opens_on_the_row_that_does_nothing() {
        let (mut child, p) = started("sleep", &["60"]);
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), true);
        assert_eq!(end.initial_sel(), 0);
        assert!(matches!(end.on_action(Action::Activate, 0), Flow::Pop));
        assert!(matches!(end.tick(), Tick::Idle));
        assert!(child.try_wait().unwrap().is_none());
        assert!(matches!(end.on_action(Action::Activate, 1), Flow::Dirty));
        until_gone(&mut end);
        assert!(pane(&mut end).contains("Ended."));
        assert_eq!(end.rows().len(), 1);
        assert!(matches!(end.on_action(Action::Activate, 0), Flow::Pop));
        child.wait().unwrap();
    }

    /// The pid is alive and is not the process the question was about.
    #[test]
    fn a_reused_pid_is_not_touched() {
        let (mut child, mut p) = started("sleep", &["60"]);
        p.id.1 += 1;
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), true);
        assert!(pane(&mut end).contains("Already gone."));
        end.signal(libc::SIGKILL);
        std::thread::sleep(Duration::from_millis(50));
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    fn rows(end: &mut End) -> Vec<String> {
        end.rows().into_iter().map(|r| r.label).collect()
    }

    fn state_of(pid: i32) -> (char, i64) {
        let s = Stat::from_file(format!("/proc/{pid}/stat")).unwrap();
        (s.state, s.nice)
    }

    /// Paused, it is offered to go on, and asked to close while paused it
    /// still hears it.
    #[test]
    fn a_pause_holds_until_it_is_let_go_on() {
        let (mut child, p) = started("sleep", &["60"]);
        let pid = p.id.0;
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), true);
        assert_eq!(rows(&mut end)[3], "pause it");
        assert!(matches!(end.on_action(Action::Activate, 3), Flow::Retarget));
        assert_eq!(state_of(pid).0, 'T');
        assert!(pane(&mut end).contains("Paused 1 of 1."));
        assert_eq!(rows(&mut end), ["back"]);
        assert!(child.try_wait().unwrap().is_none());

        // What the list would make of it next.
        let p = Machine::this()
            .sample()
            .procs
            .into_iter()
            .find(|q| q.id.0 == pid)
            .unwrap();
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), true);
        assert_eq!(rows(&mut end)[3], "let it go on");
        end.on_action(Action::Activate, 3);
        assert_ne!(state_of(pid).0, 'T');

        let p = Machine::this()
            .sample()
            .procs
            .into_iter()
            .find(|q| q.id.0 == pid)
            .unwrap();
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), true);
        end.on_action(Action::Activate, 3);
        assert_eq!(state_of(pid).0, 'T');
        let p = Machine::this()
            .sample()
            .procs
            .into_iter()
            .find(|q| q.id.0 == pid)
            .unwrap();
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), true);
        end.on_action(Action::Activate, 1);
        until_gone(&mut end);
        child.wait().unwrap();
    }

    #[test]
    fn lowered_is_every_thread_and_stays() {
        let (mut child, p) = started("sleep", &["60"]);
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), true);
        assert_eq!(rows(&mut end)[4], "lower its priority");
        end.on_action(Action::Activate, 4);
        assert_eq!(state_of(p.id.0).1, LOWEST);
        let text = tui_core::width::unstyled(&pane(&mut end)).into_owned();
        assert!(text.contains("Lowered 1 of 1.") && text.contains("raising it back needs root"));
        assert!(text.contains("sleep "), "{text}");
        // Nothing lower to go to.
        let mut lowest = p.clone();
        lowest.nice = LOWEST;
        let mut end = End::new("sleep".into(), &[&lowest], Vec::new(), true);
        assert_eq!(rows(&mut end).len(), 4);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn what_tasks_needs_is_not_offered_a_pause() {
        let p = crate::apps::tests::proc(10, 1, &["term"]);
        let mut end = End::new("term".into(), &[&p], Vec::new(), false).unpausable();
        assert!(rows(&mut end).iter().all(|r| !r.starts_with("pause")));
        // Pretended on a made-up machine, like everything else.
        let mut end = End::new("term".into(), &[&p], Vec::new(), false);
        end.on_action(Action::Activate, 3);
        assert!(pane(&mut end).contains("Paused 1 of 1."));
    }

    #[test]
    fn one_inside_the_kernel_is_said_to_be() {
        let mut p = crate::apps::tests::proc(10, 1, &["rsync"]);
        p.state = 'D';
        // A moment in there is every disk read, and not worth a word.
        let mut end = End::new("rsync".into(), &[&p], Vec::new(), false);
        assert!(!pane(&mut end).contains("in the kernel"));
        p.still = Some(Duration::from_secs(60));
        let mut end = End::new("rsync".into(), &[&p], Vec::new(), false);
        let text = pane(&mut end);
        assert!(tui_core::width::unstyled(&text).contains("rsync 10  in the kernel"));
    }

    #[test]
    fn a_made_up_machine_ends_nothing_here() {
        let (mut child, p) = started("sleep", &["60"]);
        let mut end = End::new("sleep".into(), &[&p], Vec::new(), false);
        end.on_action(Action::Activate, 2);
        assert_eq!(end.count(State::Gone), 1);
        std::thread::sleep(Duration::from_millis(50));
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn another_users_process_is_said_to_be_theirs() {
        // Root may end anything, so there is nothing to see there.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let s = Machine::this().sample();
        let Some(init) = s.procs.iter().find(|p| p.id.0 == 1) else {
            return;
        };
        let mut end = End::new("init".into(), &[init], Vec::new(), true);
        // In a container with its own users, pid 1 can be ours.
        if end.count(State::NotOurs) == 1 {
            assert!(pane(&mut end).contains("Not yours to end."));
            assert_eq!(end.rows().len(), 1);
        }
    }
}

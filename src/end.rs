//! Ending a program: what would be ended, the two ways to do it, and whether it
//! went.
//!
//! Nothing is sent until a row is picked, and the row it opens on does nothing.
//! What is sent goes through a pidfd, which is a handle on the process and not
//! on its number: a pid that was reused while the question was on the screen
//! cannot be hit by the answer.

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
            let stat = Stat::from_file(format!("/proc/{}/stat", self.id.0));
            self.inside = stat.is_ok_and(|s| s.state == 'D');
        }
    }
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
    /// When the last signal went out, and whether it was the one that asks.
    sent: Option<(Instant, bool)>,
    /// Said that it is taking long.
    late: bool,
    real: bool,
}

impl End {
    /// `procs` in the order they are to be told. `real` is false on a made-up
    /// machine, whose pids may well be somebody's here.
    pub fn new(name: String, procs: &[&Proc], notes: Vec<String>, real: bool) -> Self {
        let open = if real { Target::open } else { Target::pretend };
        Self {
            name,
            targets: procs.iter().map(|p| open(p)).collect(),
            notes,
            sent: None,
            late: false,
            real,
        }
    }

    fn count(&self, state: State) -> usize {
        self.targets.iter().filter(|t| t.state == state).count()
    }

    fn signal(&mut self, signal: i32) {
        for t in &mut self.targets {
            if t.state != State::Running {
                continue;
            }
            match &t.fd {
                Some(fd) => {
                    let _ = send(fd, signal);
                }
                None if !self.real => t.state = State::Gone,
                None => {}
            }
        }
        self.sent = Some((Instant::now(), signal == libc::SIGTERM));
        self.late = false;
    }
}

impl Screen for End {
    fn title(&self) -> String {
        format!("End {}?", self.name)
    }

    fn rows(&mut self) -> Vec<Row> {
        if self.count(State::Running) == 0 {
            return vec![Row::leaf("back")];
        }
        vec![
            Row::leaf("leave it running"),
            Row::leaf("ask it to close").detail("it can save first"),
            Row::leaf("force it to stop").detail("unsaved work is lost"),
        ]
    }

    fn footer(&self) -> String {
        "enter does what the row says".into()
    }

    fn pane(&mut self, _sel: usize, _cols: u16, _rows: u16) -> Pane {
        let mut out = Vec::new();
        let running = self.count(State::Running);
        let theirs = self.count(State::NotOurs);
        let gone = self.count(State::Gone);
        out.push(match (&self.sent, running) {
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
        if self.sent.is_none() {
            out.extend(self.notes.iter().map(|n| colour(YEL, n)));
        }
        let stuck = self
            .targets
            .iter()
            .any(|t| t.held(self.late) && t.state == State::Running);
        if self.sent.is_some() && stuck {
            out.push(colour(
                YEL,
                "Inside the kernel: it ends when it comes out, which may be never.",
            ));
        } else if self.late && running > 0 && self.sent.is_some_and(|(_, asked)| asked) {
            out.push(colour(
                YEL,
                "It was asked and has not closed. It may be waiting for an answer.",
            ));
        }
        if out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
        for t in &self.targets {
            let state = match t.state {
                State::Running if t.held(self.late) => "in the kernel",
                State::Running => "",
                State::NotOurs => "not yours",
                State::Gone => "gone",
            };
            out.push(format!("{} {DIM}{}  {state}{OFF}", t.name, t.id.0));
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
        if self.count(State::Running) == 0 {
            return Flow::Pop;
        }
        match sel {
            1 => self.signal(libc::SIGTERM),
            2 => self.signal(libc::SIGKILL),
            _ => return Flow::Pop,
        }
        Flow::Dirty
    }

    fn tick(&mut self) -> Tick {
        let Some((at, _)) = self.sent else {
            return Tick::Idle;
        };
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

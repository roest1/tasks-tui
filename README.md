# tasks-tui

`tasks`: a task manager for a Linux machine, in a terminal. What is slow right now, and every program by the app it belongs to. No root.

It follows [TMOG](https://tmog.org), the task manager by Dave Plummer, who wrote the original Windows Task Manager. [What that means](#tmog) is below.

![tasks on a made-up machine: the verdict on top, WezTerm opened into the programs running in it](docs/media/app.png)

- **The top line is the verdict.** It says whether anything is kept waiting for CPU, memory or disk, who waits the most, and who uses the most. The measure is the kernel's own [pressure stall information](https://docs.kernel.org/accounting/psi.html), so a machine that is busy while nothing waits is not called slow.
- **What the kernel ended for want of memory is said** on the top line for ten minutes, by the app or service it was in, and listed in the machine's pane while `tasks` is open. Whose memory ran out is not: that is a cause.
- **A terminal is not an answer.** The kernel counts everything started in a terminal as that terminal. Here it opens into what is running in it: a build, a Python script by its own name, each copy of a program by its folder and, if that is not enough, its terminal. A tmux pane or a tab of GNOME's terminals, each a group of its own to the kernel, goes by what is running in it.
- **`x` ends a program, or puts up with it.** Besides asking and forcing, it can pause it (it waits, holding its memory, until `x` lets it go on) or lower its priority. A whole app or service is lowered through systemd, so that every other one goes first, and `x` undoes it. Part of an app only gives way to the rest of that app, and only root may undo it. A pause is not offered for the terminal `tasks` runs in or for the desktop, since nothing could then let them go on. A program that was reading its terminal stops again when it is let go on, until you type `fg` there.
- **`x` asks first.** It lists what would be ended, and opens on the choice that does nothing. Asking lets a program save first; forcing does not. The prompt a program was typed at is left alone, so ending a build does not close its terminal. Where `x` cannot end something it is not offered, and the pane says why: what belongs to root or another user, and your own systemd, which is your whole login.
- **A browser goes by its own name.** One built on Chromium moves itself into a control group called Chromium, whatever browser it is. Here it stays with the launcher that started it, and one with no launcher, as a test's headless one, is a row of its own by what runs in it.
- **Every NVIDIA and AMD card has a row,** with its load, memory, temperature, power and the programs on it. NVIDIA's library is looked for when `tasks` starts, so the same build runs on a machine without one.
- **A process that has been inside the kernel for ten seconds without using any CPU is marked `stuck`**: it is waiting on a disk or a driver that does not answer, and no signal reaches it until it comes out. `x` says so before you press anything.
- **Heat and speed are said beside the verdict, not as its cause:** the processor within 5 °C of the limit its maker gives, or kept busy at under half its top speed, or slowed down by itself for heat since the last reading. The last is the kernel's count, which only Intel processors have, so it catches what lasts some milliseconds. It counts each time as it begins: one that goes on is said once, and its time is added when it is over. Many AMD processors give no limit, and those are never said to be near it. The machine's pane has the processor's temperature and speed, how often it slowed itself since it started, the speed of each fan its board's driver reports, and each NVMe drive's temperature (SATA drives with the `drivetemp` module), all from `/sys`. On battery, the machine's row says what the whole machine draws from it, and its pane how much is left.
- **A dash means not measured.** It is never shown as 0.

| Column | What it is |
| --- | --- |
| cpu | 100% is one CPU kept busy, as `top` counts it |
| wait | time its threads were ready to run and no CPU was free |
| memory | its own, without what it shares with others |
| swapped out | in the pane, where there is any: what the kernel moved to swap to make room; swap can be a disk, or memory it is compressed in (zram) |
| disk/s | read from and written to disks, a second; the first to give way when a name needs the room |
| gpu | 100% is one card kept busy; only on a machine with a card, where `wait` gives way when a name needs the room |

![A card: its load over the last minutes and the programs on it](docs/media/card.png)

![A program opened into its processes, with one selected](docs/media/process.png)

## TMOG

[TMOG](https://tmog.org) is Dave Plummer's task manager for macOS, Windows and Linux. He wrote the original Windows Task Manager, and what he thinks a task manager should show is taken on trust here. TMOG is a window. `tasks` is for someone who wants the same answers without leaving a terminal, on the machine in front of them or over ssh.

- **The aim is everything TMOG shows about a machine,** read the way it reads it: from the files the kernel keeps and from the system's services over D-Bus, with no root and no eBPF. [docs/tmog.md](docs/tmog.md) goes through TMOG page by page and says what of each is here. [docs/ideas.md](docs/ideas.md) has what comes next.
- **Not all of it in one program.** Starting and stopping what runs is [`services`](https://github.com/roest1/services-tui), and some of TMOG's pages are about what is installed and not what is running. [docs/ideas.md](docs/ideas.md) says where each page lands.
- **Made for Fedora and RHEL,** the two it is run on. TMOG covers three operating systems and many kinds of Linux, and two kinds of one leave less to get wrong.
- **How it looks is its own.** It is drawn in characters, for a terminal, and nothing of TMOG's window is copied.
- **It is not TMOG and has none of its code.** TMOG's source is private. What is known of it here comes from running it and reading what it puts on the screen. For a window, or for macOS or Windows, use TMOG.
- **Where it can say more, it does:** who is kept waiting and for how long, programs by the app they belong to and not by what started them, and what the kernel ended for want of memory.

## What it cannot say

- **It names who waits and who uses the most, not who caused it.** Showing the cause takes eBPF, which takes root.
- **A process's disk use is shown only if it is yours.** Others hide theirs. An app's and a service's is counted by the kernel for its control group, which anyone may read, but not every service has such a count: without one, and with processes that are not yours, it is a dash.
- **A write is counted for a process when it is made, and for an app when it reaches the drive,** often some seconds later. So an app can show less than a program in it, and then more.
- **A process that starts and ends between two readings, two seconds apart, is missed.**
- **No verdict where the kernel does not measure pressure.** RHEL needs `psi=1` on the kernel's command line.

- **On an AMD card only your own programs are listed.** The card's totals are whole, and NVIDIA lists everybody's.

## Install

Needs Linux with cgroup v2 and a Rust toolchain.

```bash
cargo install --locked --git https://github.com/roest1/tasks-tui
```

It is also a plugin to [roest1/dotfiles](https://github.com/roest1/dotfiles). On each machine that has those, add this line to `~/.config/dotfiles/plugins`:

```
tasks-tui  https://github.com/roest1/tasks-tui.git
```

Then `make install` there, now and for every update. It builds the default branch as GitHub has it, whatever is checked out in the clone. To work on it, add the path of your clone at the end of the line.

`hjkl` moves, `enter` opens, `x` ends what the cursor is on after asking how, `s` changes the sort, `/` searches, `ctrl-c` quits.

A dash means not measured. `tasks --check` says why: it reads everything once and prints each reading as measured, partly, missing or none here, with the reason, and nothing about any one process, so it can go in a bug report. It exits 1 if anything that could be measured was not.

`/` looks inside closed apps too, by name, folder, command line or pid: `/train`, `/folder:tides`, `/pid:2031`, `/python -claude`. `esc` closes them again, except around what you found.

`[` goes back a reading, two seconds at a time, through the last three minutes, and `]` comes forward again. The top line then starts with how long ago it was, readings go on underneath, and nothing can be ended from there: what is listed may have ended since. Nothing is written to disk.

The list sorts itself every two seconds, and a row that gained is seen passing the others. The cursor keeps its line meanwhile, and goes along only with what you have opened.

## Develop

`cargo test` runs the tests, and `AGENTS.md` has what not to undo. `shots/check` plays every screen on a made-up machine (`shots/setup`) and compares the text with `shots/golden`; CI runs it. It needs a checkout of [roest1/tui-core](https://github.com/roest1/tui-core) at the commit in `Cargo.lock`, beside this one or given as an argument: it builds against whatever is checked out there. When a change to a screen is meant, `shots/check --update` rewrites the stored text for you to read and commit.

## License

MIT. See [LICENSE](LICENSE).

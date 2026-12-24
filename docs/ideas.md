# Ideas

What has been talked about and not built yet, with why. The rules in `CLAUDE.md` still hold
for every line here: no root, `None` where it is not measured, and no real process list in
this repo.

## In order

`tasks` is meant to stand in for TMOG on a Linux machine, in a terminal (decided 2026-12-23).
Until then it answered one question, what is slow right now, and left the rest of a task
manager to other tools. The verdict stays the top line. What changes is that the machine's
parts get panes of their own. [tmog.md](tmog.md) has what TMOG shows, page by page, and what
of it is here.

First, a fault TMOG shares: **a card's load has to count its video engines.** `gpu.rs` takes
a card's load from one figure and a program's from the busiest of three, so a card whose
encoder is full reads as 3% busy with a program at 99% on it ([tmog.md](tmog.md), "A card").
NVML gives the encoder's and the decoder's load for the card as it does for a process.

Then these, none of them built, and none needing root:

1. **Each drive:** active time (the share of a second it had a request in flight), average
   response time, read and write rates apart, totals since boot, model, capacity, and how
   full each filesystem on it is. From `/sys/block/<drive>/stat`. Disk pressure says somebody
   waits; this says on which drive.

   **Its health** is the one reading that is not a file: nothing in `/sys` gives it without
   root. udisks2 gives anyone an NVMe drive's critical warnings and hours powered on over the
   system bus (`busctl --system introspect`, udisks2 on Fedora 45, 2026-12-23; a SATA drive's
   was not checked). It is asked through `busctl` about once a minute, as `end.rs` asks
   `systemctl`, and is a dash where udisks2 does not run. A failing drive is an answer to
   what is slow, which is why it is worth a second kind of source.
2. **Each network adapter:** rate each way, totals, link speed, addresses, and for Wi-Fi the
   network and its signal. From `/sys/class/net/<adapter>/statistics`. Only adapters that are
   hardware: TMOG adds the link speeds of virtual ones in.
3. **A process's pane:** user, state, start time, total CPU time, threads, nice number, and
   read and write apart where it is yours. `collect.rs` already reads most of them.
4. **Each CPU:** a bar for every logical CPU, kernel time apart from the rest, governor and
   frequency driver, time since boot, load averages.
5. **Memory:** available, cached, shared, compressed, committed, and use over time.
6. **Every sensor** with its lowest and highest since `tasks` started: temperatures, fans,
   voltages, a card's power. The battery's charge, cycle count and condition.
7. **What the machine is,** once: processor, cores, caches, memory, kernel, whether it is a
   virtual machine, and whether the kernel is tainted (`/proc/sys/kernel/tainted`). With the
   one-shot print below it is one command.
8. **What an app listens on:** port, protocol, and whether it is open to this machine alone
   or to the network, in the app's pane. The kernel's socket listing gives every socket's
   control group to anyone (`ss -ltun --cgroup`, kernel 7.3, 2026-12-23), and a group is an
   app here. Which process it is can be told for your own only, from `/proc/<pid>/fd`. It is
   asked over a netlink socket, not read from a file. Listening sockets only: what an app
   talks to is under "Left out on purpose". TMOG charges for this page, and lists by process.

**A part of the machine is a row, as a card is,** with its numbers in the columns and the rest
in its pane. A second screen of tabs would put the verdict out of sight while reading a drive.

Recording comes after these, if rewind shows it is wanted.

## Recording (later, and never on by itself)

- `tasks record` as a **user** systemd unit (`systemctl --user`, no root), only when someone
  turns it on. It writes to `~/.local/state/tasks/` with a size cap and is wiped with one command.
  `tasks --at 14:32` plays it back.
- `collect.rs` does not know there is a terminal, so a recorder without one fits it. Playback
  needs a stored sample format: `TASKS_WORLD` today is a made-up `/proc` folder, not recorded
  samples.
- A recording holds command lines, which hold client names, paths and hostnames. It should be
  readable only by its owner and never go into an issue or a test.
- Do it after rewind (`[`, three minutes in memory) shows how much history people actually use.

## Left out on purpose

- **Network per process or app.** Without root it takes eBPF; `/proc/<pid>/net/dev` is the
  whole network namespace, not the process. If it is ever wanted it is a separate program, of
  the kind that watches traffic (what is it talking to), not this one.
- **CPU package energy (RAPL).** `/sys/class/powercap/intel-rapl:*/energy_uj` has been
  readable by root only since 5.10 (the Platypus attack). If it is ever shown, it is a dash
  for everyone else.
- **Energy per process.** Nothing measures it; powertop estimates it from CPU time. An
  estimate would sit on the screen looking like a measurement.
- **Installed apps, a scan of disk space, kernel modules, benchmarks.** TMOG has a page for
  each. None is about what is running, so none is here. They are wanted all the same, in
  another program (decided 2026-12-23). What stays is in 1 and 7 above: how full a filesystem
  is, and whether the kernel is tainted.

## From TMOG

What TMOG is, what each of its pages shows on Linux, and how that is known:
[tmog.md](tmog.md). What it reads comes from files and D-Bus, with no eBPF and no root, so
nothing it shows is out of reach here for that reason.

**Worth taking:**

- **Suspend, resume, priority** as verbs next to ending. Built, in `x`'s question.
- **A self-test.** Built as `tasks --check`.
- **A one-shot print** (`--snapshot` in evildojo-tmog, the rebuild [tmog.md](tmog.md) names).
  It is useful over ssh and in scripts. For
  bug reports it should leave command lines and folders out unless asked. TMOG's issue tracker
  asks reporters to strip "usernames, addresses, process arguments, file paths, network
  identifiers" from what they post, the same worry as this repo's.
- **Units in the names.** Its readings are named like `memory.swap.used_bytes`,
  `cpu.package.power_w`, `battery.time_remaining_s`. Use that if recording ever needs a format.
- **Disk temperature.** Built, with the processor's, in `heat.rs`.
- **Why the word, on screen.** A click on its pressure tile gives the two figures, the
  thresholds each word starts at and which figure set it. `SOME` and `SLOW` are in
  `verdict.rs` only.
- **A process that ended stays a moment,** as a red row. Here one that starts and ends between
  two readings is missed, and one that ends just leaves.
- **A signal by name, and which CPUs a process may run on,** beside the four things `x` does.
- **For a process of your own: its environment and its open files,** from `/proc/<pid>/environ`
  and `/proc/<pid>/fd`.

**Not taking:**

- Checking for updates, licence checks and benchmarks over the network. `tasks` does not phone home.
- 60 frames a second, themes, video, detachable windows: they are about a window, not a terminal.
- A Services page. Control groups already put services in the list as apps, and starting and
  stopping them is [`services`](https://github.com/roest1/services-tui).
- A Startup apps page. Turning what starts on and off is
  [`services`](https://github.com/roest1/services-tui)' job. On GNOME the desktop's autostart
  entries are not systemd units (Fedora 45, 2026-12-23: 17 entries and no unit for any), so
  it would have to read the entries themselves.
- A Users page. It is one row on a machine with one user. Whose a process is goes in its
  pane (3 above).
- A process tree from `systemd` down. The list is apps, then programs, then processes.

**His videos, still to read.** He wrote the original Windows Task Manager, so how he thinks
about one carries over. These three were watched; nobody has read their transcripts here yet,
because YouTube is outside this session's network. Add what holds up to the lists above.

- https://youtu.be/9hCi17Qe0no
- https://youtu.be/z_mFHlUpC-g
- https://youtu.be/JccZYL4QRA8

Things to check against them, remembered and not confirmed: a task manager is opened when the
machine is already struggling, so it has to respond then (for us, the 70 ms reading on the
thread that draws, under Known in `CLAUDE.md`); and it should start fast and stay small.

**To look into:** evildojo-tmog counts ZFS's reclaimable ARC as cache, because `MemAvailable`
does not. The verdict uses pressure and rows use their own memory, so neither should be
wrong on ZFS. Any "memory free" figure we ever show would be.

# Ideas

What has been talked about and not built yet, with why. The rules in `CLAUDE.md` still hold
for every line here: no root, `None` where it is not measured, and no real process list in
this repo.

## In order

`tasks` is a task manager for a terminal, after TMOG (decided 2026-12-23; the README's "TMOG"
says what that means). The aim is everything TMOG shows, on Fedora and RHEL, across this
program and [`services`](https://github.com/roest1/services-tui). Until then `tasks` answered
one question, what is slow right now, and left the rest of a task manager to other tools.
The verdict stays the top line. What changes is that the machine's parts get panes of their
own. [tmog.md](tmog.md) has what TMOG shows, page by page, and what of it is here.
"Where each of TMOG's pages lands" below has the whole of it in one table.

Proposed, none of it built, and none of it needing root:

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
6. **Every sensor** with its lowest and highest since `tasks` started: temperatures, fans
   (their speed now is shown), voltages, a card's power. The battery's charge, cycle count and condition.
7. **What the machine is,** once: processor, cores, caches, memory, kernel, whether it is a
   virtual machine, and whether the kernel is tainted (`/proc/sys/kernel/tainted`). With the
   one-shot print below it is one command.
8. **What an app listens on:** port, protocol, and whether it is open to this machine alone
   or to the network, in the app's pane. The kernel's socket listing gives every socket's
   control group to anyone (`ss -ltun --cgroup`, kernel 7.3, 2026-12-23), and a group is an
   app here. Which process it is can be told for your own only, from `/proc/<pid>/fd`. It is
   asked over a netlink socket, not read from a file. Listening sockets only: what an app
   talks to is under "Left out on purpose". TMOG charges for this page, and lists by process.
9. **Readings twice a second, on a thread of their own.** A reading takes about 70 ms on the
   thread that draws, and comes every two seconds. A stall shorter than that is averaged
   away twice: by the gap between readings, and by the kernel's ten-second average, which is
   what the verdict reads. `/proc/pressure/*` also has `total=`, microseconds waited since
   boot, and the difference between two readings is how long something waited in between,
   to the microsecond. That and the machine's own totals cost little, so they can be read
   twice a second, and the top line can say "stalled 300 ms in the last second". The process
   table stays at two seconds: twice a second it would be 14% of a CPU. TMOG reads all of it
   twice a second, at 42 ms a reading on the same laptop ([tmog.md](tmog.md)). The list
   still sorts every two seconds, so rows do not jump more than they do.
10. **What a program writes, a second.** `/proc/<pid>/io` has `wchar`: every byte the process
    wrote to anything, a file, a pipe, a socket or its terminal. Among the programs in a
    terminal it says which one is making the terminal work, which CPU does not: the terminal
    is busy drawing what another program prints. It is a clue and not proof, since a file
    counts the same as the screen, and it is there for your own processes only. `collect.rs`
    reads that file already, for disk.
11. **More of a card:** its fan, the clocks of its processor and its memory, how fast its link
    to the machine is, and the load of each engine apart, where there is the busiest alone.
    NVML has each. An AMD card's clock and link speed are in `/sys` beside what is read now.
12. **More of a process:** the most memory it has held (`VmHWM`), how many files it has open,
    and for one of your own what it is doing now: the system call it is in
    (`/proc/<pid>/syscall`), which is the first thing to ask of one marked `stuck`. A sample
    of its stack is `eu-stack`'s, where elfutils is installed. Kernel stacks are root's.
13. **Following one process:** a row that stays on the screen while the list sorts around it,
    with its numbers over time in the pane.
14. **A small view,** as TMOG's Popout is: the top line, a meter each for CPU, memory, disk
    and a card, and the five programs using the most, in a few lines for a split pane.
15. **Who is on the machine:** a row for each user signed in, which opens into that user's
    sessions. A session says where it came from (this machine's own screen and keyboard, or
    the address of the machine it came in from), what signed it in, since when, and whether it
    is the one in front. logind has each of these for anyone to read (`loginctl`, systemd 262
    on Fedora 45, 2026-12-24), and is asked as `end.rs` asks `systemctl`. The user's CPU,
    memory and number of processes are their control group's, `user-<uid>.slice`.

    This was left out on 2026-12-23 as one row on a machine with one user. It is taken
    (2026-12-24) because one user still has more than one way in: the desk, and each SSH
    connection from another machine.

    A list of logind's sessions as they come is wrong in five ways, and TMOG 1.1.1 shows the
    first two ([tmog.md](tmog.md), "Users"):

    - **A user's own `systemd --user` is a session,** of class `manager`. Nobody signed in to
      it, so it is no row.
    - **A desktop's programs are not in its session.** On GNOME the session's own group held
      3 processes and the user's manager, which belongs to no session, 145 (Fedora 45,
      2026-12-24). So the count is the user's. A session gets one of its own only where it
      holds its programs, as an SSH session and a text console do.
    - **A remote session is not always `sshd`'s.** One over Tailscale SSH was signed in by
      `tailscaled` (2026-12-24). Whether it is remote is logind's `Remote`, never the name of
      what signed it in.
    - **A session somebody left stays** while one of its programs runs, a `tmux` for one, in
      the state `closing`. It reads "left, 2 still running", not as somebody there. Not
      checked here.
    - **`su` and `sudo` start no session.** Who signed in is `/proc/<pid>/loginuid`, which
      anyone may read of any process, so the pane of a root shell reached through `sudo` can
      say whose it is.

    Ending one of your own sessions (`loginctl terminate-session`) goes beside `x`, with the
    same confirming. Not checked that logind lets a user do it without a password. Sending a
    user a message, switching user and managing accounts are not taken: they are a desktop's.

    Not decided: whether a user is a row beside the cards and drives, or a way to group the
    list.

**A part of the machine is a row, as a card is,** with its numbers in the columns and the rest
in its pane. A second screen of tabs would put the verdict out of sight while reading a drive.

Recording comes after these, if rewind shows it is wanted.

## Where each of TMOG's pages lands

The numbers are the ones under "In order".

| TMOG | Here |
| --- | --- |
| Summary | the top line and the machine's pane, then 9 and 14 |
| Performance | 1, 2, 4, 5, 6 and 11 |
| Processes | 3, 10, 12, 13 and "Worth taking" below |
| System Info | 7, and `tasks --check` for its Capabilities |
| Services, Startup apps | [`services`](https://github.com/roest1/services-tui) |
| Users | 15 |
| Power & Freq | 6 |
| Flight Recorder | "Recording" below |
| Connections | 8 for what listens; what an app talks to is left out |
| Installed Apps, Drivers, Disk Space, Benchmarks | another program, not decided which; `services` may take some |
| Remote connections | a page for a phone, as another program |
| Popout | 14 |
| Meters in the notification area, disk lights, screensaver, video recording | not taken: they are about a desktop |

## To check, and to mend

- **An AMD card whose encoder is busy.** A program's load there is its busiest engine's and
  the card's is `gpu_busy_percent`, so what an NVIDIA card had wrong (`gpu::busiest`) may be
  wrong there too. Not looked at.
- **A SATA drive's health** from udisks2 (1 above). Only an NVMe drive's was read.
- **`shots/check` where something else writes into the folder.** It compares the whole of
  `shots/golden`, so a file that is not a shot fails it, and `--update` deletes the folder
  first. A sandbox that keeps files of its own in every folder did both. It should look at
  `*.txt` and nothing else.
- **`end::tests::the_kernel_is_asked_whose_a_process_is` takes process 1 for somebody
  else's.** In a sandbox with process numbers of its own it is yours, and the test fails.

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
  another program (decided 2026-12-23), and `services` may take some of them. What stays is
  in 1 and 7 above: how full a filesystem is, and whether the kernel is tainted.
- **A view from a phone.** TMOG has an iPhone app for its Summary and Performance pages. A
  terminal does not reach a phone. `collect.rs` knows nothing of a terminal so that a page
  can read a machine through it, and that page is another program.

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

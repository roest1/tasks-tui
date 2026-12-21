# Ideas

What has been talked about and not built yet, with why. The rules in `CLAUDE.md` still hold
for every line here: no root, `None` where it is not measured, and no real process list in
this repo.

## In order

1. **Killed for memory.** Each control group's `memory.events` counts `oom_kill`, readable
   without root. "The kernel ended a process of Firefox for memory 3 min ago" answers why a
   tab died. It belongs beside the verdict, as what happened, not who caused it.
2. **A disk column.** Already read: `/proc/<pid>/io` per process (our own only) and `io.stat`
   per control group (everyone's). Today the rate is only in the pane (`screen.rs`, `fact("disk", …)`)
   and in the verdict. One column, read and write together, and a key for `s`. It can give way
   for a name as `gpu` makes `wait` give way. Split read from write only if a case shows the
   split changes what someone does.
3. **Rewind while open.** Keep the last N samples in memory and step back through them. No
   file, no service. It answers "it was slow two minutes ago and now it is not".
4. **Too hot, or held back.** CPU temperature from `/sys/class/hwmon` (`coretemp`, `k10temp`)
   and `/sys/class/thermal`; its speed against its top speed from
   `/sys/devices/system/cpu/cpu*/cpufreq` (`scaling_cur_freq` against `cpuinfo_max_freq`). A
   state beside the verdict, not a culprit. `scaling_cur_freq` is what the kernel last asked
   for; the real speed (APERF/MPERF) needs the MSRs, which need root, so it is left out.
5. **Battery draw.** `/sys/class/power_supply/BAT*/power_now`, or `current_now` times
   `voltage_now`. The whole machine, on battery only; a dash on mains.
6. **Gentler than ending.** Pause (`SIGSTOP`/`SIGCONT`) and lower priority (renice up, which
   needs no root) from the same question `x` asks, through the same checked pidfd. "Let the
   build run, but not against my editor." Raising priority back needs root, so the question
   should say a lowered process stays lowered.
7. **Swap per process.** `VmSwap` in `/proc/<pid>/status`: who was pushed out under memory
   pressure.
8. **Stuck in the kernel.** A process in state `D` does not die from a signal. Say so on its
   row and in the question, instead of `x` seeming not to work.

## Recording (later, and never on by itself)

- `tasks record` as a **user** systemd unit (`systemctl --user`, no root), only when someone
  turns it on. It writes to `~/.local/state/tasks/` with a size cap and is wiped with one command.
  `tasks --at 14:32` plays it back.
- `collect.rs` does not know there is a terminal, so a recorder without one fits it. Playback
  needs a stored sample format: `TASKS_WORLD` today is a made-up `/proc` folder, not recorded
  samples.
- A recording holds command lines, which hold client names, paths and hostnames. It should be
  readable only by its owner and never go into an issue or a test.
- Do it after rewind (3) shows how much history people actually use.

## Left out on purpose

- **Network per process or app.** Without root it takes eBPF; `/proc/<pid>/net/dev` is the
  whole network namespace, not the process. If it is ever wanted it is a separate program, of
  the kind that watches traffic (what is it talking to), not this one.
- **CPU package energy (RAPL).** `/sys/class/powercap/intel-rapl:*/energy_uj` has been
  readable by root only since 5.10 (the Platypus attack). If it is ever shown, it is a dash
  for everyone else.
- **Energy per process.** Nothing measures it; powertop estimates it from CPU time. An
  estimate would sit on the screen looking like a measurement.

## What TMOG does

TMOG ("Task Manager OG") is Dave Plummer's task manager for macOS, Windows and Linux; the Linux
one is C++ and Qt 6. Its source is private
([its public issue tracker says so](https://github.com/PlummersSoftwareLLC/tmog-feedback)).
What follows is from the notes of
[evildojo-tmog](https://github.com/mikedesu/evildojo-tmog) (`docs/RECON.md`, MIT), a rebuild
whose author read the 0.1.1 AppImage's strings and libraries without running it. It is one
third party's reading of one beta, and not checked here.

**No eBPF.** It links Qt, libstdc++ and libsystemd, and nothing for BPF. Everything it shows
comes from files:

- `/proc`: `stat`, `cpuinfo`, `loadavg`, `meminfo`, `vmstat`, `pressure/memory`, `diskstats`,
  `net/dev`, `net/{tcp,tcp6,udp,udp6,unix}`, and per process `stat`, `statm`, `status`,
  `cmdline`, `exe`.
- `/sys`: `devices/system/cpu` (`cpufreq`: speeds, driver, governor), `class/block`,
  `class/net`, `class/hwmon` (temperatures, fans, voltages), `class/powercap` (RAPL, so
  power for root only on today's kernels), `class/power_supply` (battery).
- systemd and logind over D-Bus, for its Services and Users pages.

So its thermals and energy are what `/sys` gives anyone, as in 4 and 5 above. Its per-process
sockets come from the `/proc/net` tables and each process's open files, which shows only your
own processes without root. That page is in its paid tier.

**Worth taking:**

- **Suspend, resume, priority** as verbs next to ending. The same as 6.
- **A self-test.** `--self-test` runs every reading once and exits non-zero on a failure. For us,
  `tasks --check` could print each reading as measured or missing and why (no `psi=1`, no
  NVML, someone else's `/proc/<pid>/io`). Someone with a dash on their screen can then find out
  why without reading code. CI can run it too.
- **A one-shot print** (`--snapshot` in the rebuild). It is useful over ssh and in scripts. For
  bug reports it should leave command lines and folders out unless asked. TMOG's issue tracker
  asks reporters to strip "usernames, addresses, process arguments, file paths, network
  identifiers" from what they post, the same worry as this repo's.
- **Units in the names.** Its readings are named like `memory.swap.used_bytes`,
  `cpu.package.power_w`, `battery.time_remaining_s`. Use that if recording ever needs a format.
- **Disk temperature.** NVMe drives show up in `/sys/class/hwmon` (name `nvme`) without root.
  How worn a drive is (SMART) needs root, so leave it out.

**Not taking:**

- Checking for updates, licence checks and benchmarks over the network. `tasks` does not phone home.
- 60 frames a second, themes, video, detachable windows: they are about a window, not a terminal.
- A Services page and a Users page. Control groups already put services in the list as apps.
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

**To look into:** the rebuild counts ZFS's reclaimable ARC as cache, because `MemAvailable`
does not. The verdict uses pressure and rows use their own memory, so neither should be
wrong on ZFS. Any "memory free" figure we ever show would be.

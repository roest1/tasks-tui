# AGENTS.md — tasks-tui

`tasks`: a task manager for a terminal, after TMOG (the README's "TMOG" says what that
means): what is slow right now, and every program by its app. Built on
[roest1/tui-core](https://github.com/roest1/tui-core). **This repo is public:** no real
process list goes in it, in a picture, a test or an issue. They hold client names, paths and
hostnames.

## Layout

- `src/collect.rs` — reads `/proc` and the control groups. It must not learn that a terminal
  exists: something other than this TUI is meant to read a machine through it.
- `src/apps.rs` — processes as programs, and programs as apps. `name` says what a process is
  called, `home` which app a control group is.
- `src/gpu.rs` — the cards. NVIDIA through NVML, loaded at run time; AMD through `/sys` and
  each process's open graphics files.
- `src/heat.rs` — how hot the processor and the drives are, how often the processor slowed itself
  for it, how fast it and the fans run and
  what the machine draws from its battery, from `/sys`. A sensor's name differs by maker: a new one goes in `CPU_CHIPS`.
- `src/draw.rs` — meters and charts, in characters.
- `src/verdict.rs` — the top line.
- `src/screen.rs` — the list.
- `src/check.rs` — `tasks --check`: each reading, measured or not and why. It names no
  process, so what it prints can be pasted into an issue.
- `src/end.rs` — the question `x` asks, and the sending.
- `deps.conf`, `app/deps.sh` — what makes this a dotfiles plugin. A merge to `main` reaches
  every machine that lists it at its next `make install`: this repo's CI is the only gate.
- `shots/` — `setup` makes up a machine as two samples one second apart, which `tasks` reads
  when `TASKS_WORLD` is set. `check` compares every `*.scene` with `golden/`.

## Things not to undo

- **No root, and nothing that asks for it.** A reading that needs root is left out and said to
  be missing. If eBPF is ever added it is a separate program this one can do without.
- **What was not measured is `None`, and a dash on screen.** Never 0.
- **The verdict never says who caused it.** Pressure shows who waits. The program using the
  most is named beside it, as that and no more.
- **A process killed for memory is told by what it was in** (`verdict::killed`), from each
  group's `memory.events` and `/proc/vmstat`. A group seen for the first time is not news:
  its count may be from yesterday. What it was in is not what ran out.
- **Waiting time is summed over `/proc/<pid>/task/*/schedstat`.** `/proc/<pid>/schedstat` is
  the main thread's alone: 16 s against 27 s for a terminal emulator.
- **An app's disk use is its control group's** (`io.stat`), which anyone may read.
  `/proc/<pid>/io` is its owner's alone, so a process row of somebody else's has a dash.
  A group with no count goes by the nearest one above it in the same service, or by its own
  processes, never by nothing: an app would come out below a program in it.
- **Only drives are counted** (`Machine::not_drives`). Swap compressed in memory (zram) is in
  `io.stat` beside them, and a disk stacked on another is in it twice.
- **Memory is resident less shared.** Summing whole resident sizes counts a browser's
  libraries once for each of its processes.
- **A signal goes through a pidfd whose start time was checked after it was opened.** A pid is
  reused, and the question can stand on the screen for an hour. Never `kill(pid)`.
- **On a made-up machine nothing is sent** (`Tasks::real`): its pids are somebody's here.
- **Ending opens on the row that does nothing,** and asks even for one process.
- **`x` is offered only where it can end something** (`Tasks::to_end`, `Tasks::spared`). The
  footer leaves it out elsewhere, and the pane says why. Whose a process is gets asked of the
  kernel, with signal 0: its uid is not the answer when `tasks` runs as root.
- **A whole app or service is lowered with systemd's `CPUWeight=idle`, never a nice value**
  (`End::whole`). The CPUs are shared out between control groups first: at nice 19, an app in its
  own group still got 49% of a CPU against 49% for another at 0. Offered only where the weight was
  the default, so undoing it loses nobody's setting.
- **A priority inside an app is set by number, between two looks through the pidfd that find the process
  alive** (`Target::lower`), on every thread. Alive before and after, the number was its own.
- **No pause for what `tasks` is drawn by or the desktop** (`End::unpausable`): nothing could let
  them go on. In tmux and its like that is also the terminal around it (`seen_through`), which
  did not start `tasks`.
- **One thing of the user's own is refused: their systemd,** which takes the whole login with
  it even when asked nicely. Everything else is theirs to end, because the day it is needed is
  the day something is stuck. Do not grow the list.
- **`stuck` is ten seconds in state `D` with no CPU used** (`Proc::stuck`). Not `D` at two samples:
  a healthy disk read is in it at most of them. A signal to one waits for it to come out of the
  kernel, and `x` says that.
- **The warnings on a desktop are two** (`holds_the_desktop`). Until 2026-12-17 `pipewire`
  said it could log you out, as `gnome-shell` did, and a warning that is mostly wrong is not
  read. Only GNOME's shell and the session bus are known to take the desktop with them.
- **Hot is the maker's own limit less 5 °C** (`Heat::NEAR`), and held back is busy at under half
  the top speed. Neither is said where the limit or the speed is not known:
  `k10temp` gives no limit for many AMD processors, and a number of our own would be a guess.
- **Slowing down for heat is the kernel's count, never worked out from a temperature**
  (`Heat::throttled`). It lasts milliseconds: 84 at the longest on a desktop that did it over 5,000
  times in five days (2026-12-29). Every CPU keeps its own count of the one package, so one
  CPU's is taken and never the sum: the one with the most time in it. The highest count has
  repeats, one for each interrupt a CPU takes for its own core meanwhile (7,265 against 6,326 on
  14 of that desktop's 28 CPUs), and the lowest may be 0 where one CPU is sent the package's interrupts.
- **Fans are asked every ten seconds, not at each reading** (`collect::FANS`), and shown in rpm
  alone: a driver's top speed can be wrong. Dell's gave 2,800 as a fan's least and its most.
- **NVML is loaded, never linked.** One build has to run on a machine with no NVIDIA card.
- **A card is as busy as its busiest engine** (`gpu::busiest`), as a program on it is, and
  the screen says which where it is not the one that draws. NVML's figure for a card leaves
  the video engines out: 3% with its encoder at 100%, beside a program at 99% of it.
- **An idle NVIDIA card has no samples for its processes.** Their load is 0 when the card's is
  0, and not measured otherwise.
- **Charts are characters, not pictures,** so they show over ssh and in any terminal. A meter
  gets a mark only where there is a limit to be near: full is bad for waiting, and it is what
  a card is for.
- **A group named for Chromium is not an app called that** (`apps::browsers`). What is built on
  Chromium moves out of its launcher's group into `app-org.chromium.Chromium-PID.scope`, and
  only some give an id of their own. By that name a browser was in one row with every headless
  one a test ran, and `x` ended them all. The scope it was launched in says what it is, where that
  was made for it or for a script that runs it. One started from a terminal is a row of its own: a
  terminal's scope was made for the terminal, which can be ended without it.
- **`sshd` and its like are doors** (`apps::lets_in`): what they run is nobody's helper.
- **The cursor keeps its line while the list sorts itself** (`Held`). Until 2026-12-17 it went
  with its row, which took it away from someone moving down the list. What has been opened is
  being read, so on that or in it the cursor goes where it goes. `x` names what it would end,
  because another row can arrive under the cursor between looking and pressing.
- **A search opens everything** (`Tasks::searched`), because what is in a closed app is running
  all the same. `open` is left alone meanwhile, so the list goes back to what it was, and the
  cursor stays on the row that was found instead of on its line.
- **`x` counts what a search hides.** On an app narrowed to one process it still ends them all,
  and the question says how many of them are not on the screen.
- **Going back (`[`) shows a reading kept in memory** (`Tasks::past`, `KEEP`), never a file.
  The top line says how long ago, and `x` is not offered: a pid in the past may be somebody
  else's now. What is killed while back there is still news, and counted from the newest.
- **Every row has a `Key`**, hashed into `Row::moves_as`, which is what lets tui-core show rows
  passing each other. A row whose key changes with what it says would vanish and reappear.
- **An app is found by its id, never its name** (`App::id`). Two launchers can give one name, as a
  browser's package and its Flatpak do, and by name `x` on the second asked to end the first.
- **`SOME` and `SLOW` in `verdict.rs` came from a laptop:** 11% for a moment with its CPUs 5%
  busy, 32% with twice as many busy loops as CPUs. Move them on evidence of that kind.
- **A child is a program of its own only when a person started it:** first on its terminal, or
  run from a prompt. The rest are helpers, or an agent's every `grep` would be a row.
- **A tmux pane or a GNOME terminal's tab goes by what runs in it** (`apps::spawned`). The kernel
  has only a random name for it. That name stays the app's id, so the row does not come and go
  with each command.
- **Names and command lines are written by the processes themselves.** `collect::printable`
  takes out what a terminal would act on.

## Known

- A reading took about 70 ms on a laptop with 660 processes (4% of one CPU at one every two
  seconds, cards included), on the thread that draws. If that is ever felt, move it to another thread.

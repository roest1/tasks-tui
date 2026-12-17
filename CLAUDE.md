# CLAUDE.md — tasks-tui

`tasks`: what is slow right now, and every program by its app. Built on
[roest1/tui-core](https://github.com/roest1/tui-core). **This repo is public:** no real
process list goes in it, in a picture, a test or an issue. They hold client names, paths and
hostnames.

## Layout

- `src/collect.rs` — reads `/proc` and the control groups. It must not learn that a terminal
  exists: something other than this TUI is meant to read a machine through it.
- `src/apps.rs` — processes as programs, and programs as apps. `name` says what a process is
  called, `home` which app a control group is.
- `src/verdict.rs` — the top line.
- `src/screen.rs` — the list.
- `src/end.rs` — the question `x` asks, and the sending.
- `shots/` — `setup` makes up a machine as two samples one second apart, which `tasks` reads
  when `TASKS_WORLD` is set. `check` compares every `*.scene` with `golden/`.

## Things not to undo

- **No root, and nothing that asks for it.** A reading that needs root is left out and said to
  be missing. If eBPF is ever added it is a separate program this one can do without.
- **What was not measured is `None`, and a dash on screen.** Never 0.
- **The verdict never says who caused it.** Pressure shows who waits. The program using the
  most is named beside it, as that and no more.
- **Waiting time is summed over `/proc/<pid>/task/*/schedstat`.** `/proc/<pid>/schedstat` is
  the main thread's alone: 16 s against 27 s for a terminal emulator.
- **Memory is resident less shared.** Summing whole resident sizes counts a browser's
  libraries once for each of its processes.
- **A signal goes through a pidfd whose start time was checked after it was opened.** A pid is
  reused, and the question can stand on the screen for an hour. Never `kill(pid)`.
- **On a made-up machine nothing is sent** (`Tasks::real`): its pids are somebody's here.
- **Ending opens on the row that does nothing,** and asks even for one process.
- **The cursor is on a `Key`, not a row number.** The list is sorted again every two seconds,
  and a kept number would be another program each time.
- **`SOME` and `SLOW` in `verdict.rs` came from a laptop:** 11% for a moment with its CPUs 5%
  busy, 32% with twice as many busy loops as CPUs. Move them on evidence of that kind.
- **A child is a program of its own only when a person started it:** first on its terminal, or
  run from a prompt. The rest are helpers, or an agent's every `grep` would be a row.
- **Names and command lines are written by the processes themselves.** `collect::printable`
  takes out what a terminal would act on.

## Known

- A reading took about 70 ms on a laptop with 660 processes (3.5% of one CPU at one every two
  seconds), on the thread that draws. If that is ever felt, move it to another thread.

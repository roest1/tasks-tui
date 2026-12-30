# TMOG, page by page

What does TMOG show on a Linux machine, on every page, menu and dialog, and which of it does
`tasks` have? What `tasks` takes from it, and in what order, is in [ideas.md](ideas.md).

TMOG ("Task Manager OG") is Dave Plummer's task manager for macOS, Windows and Linux. He
wrote the original Windows Task Manager. The Linux one is C++ and Qt 6, and its source is
private ([its public issue tracker says so](https://github.com/PlummersSoftwareLLC/tmog-feedback)).
Seven of its pages are free and seven are paid ("Pro").

## How this is known

Everything here is an observation of somebody else's program, and goes stale when it changes.
All of it is TMOG 1.1.1, the x86_64 AppImage from tmog.org, on 2026-12-23, on a Fedora 45
laptop (AMD processor with its own Radeon graphics, one NVMe drive, Wi-Fi, a battery), run
without root. The file's SHA-256 matched the one tmog.org publishes for it. A line that says
"on the desktop" is the same file on the same day on a Fedora 45 desktop (Intel processor
with two kinds of core, an NVIDIA card, no battery), captured and not driven.

- **Captured:** the program draws a page to a file by itself with `--capture=FILE --page=NAME`
  (see "Options its manual does not list"). A capture is taken as the window opens, so its
  charts are empty.
- **Driven:** the real window on an invisible X screen (Xvfb), with pointer and keys faked
  through XTest, a screenshot after each step. This is where the menus, the dialogs, the pane
  for a selected row and the filled charts come from.
- **Read:** the program carries its whole interface text, 1,540 strings, as two translation
  tables that say which part of the window each string belongs to. A line marked "(text)"
  comes from there and was not seen on screen: it may belong to a state this machine never
  reached, or to another platform.
- **Logged:** `TMOG_NETWORK_LOG=FILE` makes it write every request it sends.
- **Not decompiled.** The program was run and its own text was read. Its code was not, so
  nothing here says how it computes anything beyond what it prints on screen.
- **The paid pages were not unlocked, and will not be:** seeing them on real data is not
  worth the price of a licence (decided 2026-12-23). Each draws made-up sample data under the
  word SAMPLE, so its columns are known and how well it works on a real machine is not.
- **The pictures are not in this repo.** They hold a real process list.
- **Read by somebody else, earlier:** the notes of
  [evildojo-tmog](https://github.com/mikedesu/evildojo-tmog) (`docs/RECON.md`, MIT), a rebuild
  whose author read the 0.1.1 AppImage's strings and libraries without running it. It links
  Qt, libstdc++ and libsystemd, and nothing for BPF, so everything it shows comes from files
  and D-Bus:
  - `/proc`: `stat`, `cpuinfo`, `loadavg`, `meminfo`, `vmstat`, `pressure/memory`,
    `diskstats`, `net/dev`, `net/{tcp,tcp6,udp,udp6,unix}`, and per process `stat`, `statm`,
    `status`, `cmdline`, `exe`.
  - `/sys`: `devices/system/cpu` (`cpufreq`: speeds, driver, governor), `class/block`,
    `class/net`, `class/hwmon` (temperatures, fans, voltages), `class/powercap` (RAPL, so
    power for root only on today's kernels), `class/power_supply` (battery).
  - systemd and logind over D-Bus, for its Services and Users pages.

  So its thermals and energy are what `/sys` gives anyone. Its per-process sockets come from
  the `/proc/net` tables and each process's open files, which shows only your own processes
  without root, and that page is paid. It is one third party's reading of one beta. The run
  above did not watch which files 1.1.1 opens. What it showed fits the list, with one more
  source: drive health comes from udisks2 over the system bus.

## What it asks of the machine

- **No root.** It reads what its user may read and says what it could not. File > Run as
  administrator starts a second copy through `pkexec` for the rest.
- **Two readings were refused here,** and it says for each what was refused, what that
  affects and what would grant it: CPU package power (`/sys/class/powercap/*/energy_uj`, for
  which its [Linux notes](https://tmog.org/linux.html) give a udev rule that lets one group
  read it), and memory module facts (`/sys/firmware/dmi/tables/DMI`, root only because the
  same table holds serial numbers).
- **It names a process by pid and start time,** and signals through a pidfd where the kernel
  has them, as `end.rs` does.
- **It samples every 500 ms** by default ("High, 2/sec"; the choices are 0.5, 1, 2 and 4 a
  second). One reading of the process table took it 42 ms with some 660 processes.
- **It asks tmog.org three things on every start:** `app-control.json` (switches
  for the paid offer and its links), then five seconds later `downloads/release-linux-x86_64.json`
  and `downloads/release-linux.json` (the newest version). "Check for Updates on App Start"
  is on by default. Its text also names a licensing server for activating a key.

## The window

- **Sidebar:** Summary, Performance, Processes, System Info, Startup apps, Users, Services,
  then under PRO: Power & Freq, Flight Recorder, Connections, Installed Apps, Drivers, Disk
  Space, Benchmarks. Settings and Colors at the foot. Every page has a Refresh button.
- **File:** Run new task (Ctrl+N), New Video Recording (Ctrl+Shift+N), Run as administrator,
  Exit (Ctrl+Q).
- **Edit:** Find (Ctrl+F).
- **View:** every page (Ctrl+1 to Ctrl+0 for the first ten, Ctrl+, for Settings), previous and
  next page (Ctrl+PgUp, Ctrl+PgDn), drives as one or each, network adapters as one or each,
  cards as one or each, Disk Light Settings, hide the sidebar (Ctrl+Shift+S), hide the status
  bar, full screen (F11), text bigger and smaller (Ctrl+=, Ctrl+-), Display Color, Popout.
- **A page's own menu** sits beside View. Performance's lists every device (Ctrl+Alt+1 to 9).
- **Help:** Buy a License, Enter License Key, Check for Updates, Provide Feedback, Privacy
  Promise, About (version and build, with Copy).
- **Status bar:** a dot with "Native providers healthy" or how many are degraded or
  unavailable (it opens their diagnostics), the process count, the machine's IP address (it
  opens the network page), the number of the current sample, and the controls for recording.
- **F12** starts the screensaver.

## Summary

- **Four meters:** CPU %, clock speed, temperature, GPU %, with the clock speed as the title.
- **CPU Overview:** one chart with three lines, utilization, temperature (its own axis, 0 to
  110°) and kernel time. Under it the number of logical processors and the speed. A click
  goes to its history.
- **Top CPU processes,** as many as fit (18 here): pid, name, CPU, GPU, memory. A row lights
  up when it changes. It can be by memory instead (text).
- **Memory Utilization:** a meter, a chart scaled to its own range, used of total, available,
  cached, swap.
- **Tiles:** System Pressure, network (rate, link speed, and the scale of its meter, which is
  the recent peak), each drive (active time, read, write, health), each card (temperature,
  power). CPU power and energy tiles exist (text).
- **System Pressure** is a word, LOW, ELEVATED, HIGH or CRITICAL, from two figures. A click
  explains it on screen:
  - Load demand: the one-minute load average ÷ logical processors × 100. ELEVATED from 100%,
    HIGH from 150%, CRITICAL from 200%.
  - Memory stalls: PSI `some avg10` for memory. ELEVATED from 10%, HIGH from 25%, CRITICAL
    from 50%.
  - On the tile's meter the words begin at 40%, 65% and 85%.
  - The higher of the two sets the word and is named as the primary driver. Then the three
    processes using the most CPU, called "contributors", and a sentence that neither figure
    can be put down to this instant.

In `tasks`: the top line and the machine's pane. Pressure for CPU, memory and disk, each over
10 s, 1 min and 5 min, who waits most and who uses most. TMOG takes CPU from the load
average, which also counts tasks waiting on a disk, and has no figure for disk. No kernel
time, no network, no line for a drive, no memory over time.

## Performance

A list of devices on the left, each with a small chart and its headline figure, and the
selected one on the right: a title, a 40-segment meter, one large number, one or two charts,
then facts. Older history is drawn compressed, so a chart holds more time than its width.

### CPU

- A chart for each logical processor, or one for all ("All CPUs Combined", "CPUs Expanded",
  and "Efficiency vs Performance" where the processor has two kinds of core). A right-click
  offers "Show kernel times" and Copy.
- Utilization, speed, processes, threads, up time.
- Base speed, sockets, physical cores, logical processors, virtualization, virtual machine,
  frequency driver, governor.
- On the desktop the charts of the two kinds of core are tinted apart, and System Info counts
  them: 8 performance cores and 12 efficiency cores.

In `tasks`: one total, one chart, speed now and at most.

### Memory

- A chart titled "Memory pressure".
- Capacity, used, available, cached, swap used, compressed.
- Buffers, shared, slab, memory PSI `some`.
- Speed, slots used, form factor and type are replaced by three lines saying which file was
  refused, what access it needs and where the grant is described.

In `tasks`: used of total, swap used of total, memory pressure over three spans, what each
app has swapped out.

### A drive

- One for each physical drive, by its model, or all as one.
- A chart of active time and a chart of transfer rate.
- Capacity, read rate, write rate, total read, total written.
- Formatted, system disk, type, logical block size, I/O scheduler, average response, SMART.
  Where SMART cannot be read: the reason, what to install and what it is.
- Drive temperature, power-on time, SMART errors (text).

In `tasks`: each drive's temperature against its limit, disk pressure, disk use by app.
Nothing for one drive.

### Network

- All adapters as one, or each, virtual ones included.
- A chart of throughput.
- Receive, send, total received, total sent.
- Interface, type, hardware address, MTU, operational state, link speed, IPv4, IPv6.
- For Wi-Fi: network name, signal strength, channel frequency (text).

In `tasks`: nothing.

### A card

- PCI address and driver. A chart of utilization and one of memory in use.
- Capacity, used, utilization, current clock, power draw, temperature.
- Max clock, dedicated memory, shared memory, video encode, video decode, PCIe link,
  graphics API, physical location, driver version.
- A chart for each engine (text).
- Its load by process is measured for your own processes only, and it says so (text).
- On the desktop, for the NVIDIA card: all of the above but shared memory and graphics API,
  which read "Unavailable", and fan speed, power limit, memory clock and maximum memory
  clock as well.
- **A card whose video encoder is full reads as idle.** With one program encoding video and
  nothing else on the card, the driver's own tool gave 3% for the card and 100% for its
  encoder. TMOG's large number and its meter said 2.0%. "Video encode: 100.0%" was one of
  twelve small facts under them. Its Summary had the card at 3% and, in the list beside it,
  the encoding program at 99.0% of the card.

In `tasks`: load, memory, temperature, power, load over time and the programs on the card.
An NVIDIA card's load is its busiest engine's, and says "encoding video" or "decoding video"
where that is the one. No clock, and no figure for each engine apart.

### Energy

- A chart of watts.
- Power, power source, battery charge.
- Charging, cycle count, condition.
- Time remaining, low-power mode (text).
- On the desktop, with no battery: "Power access restricted" in the list, "Access denied" in
  place of the number, and the file that was refused. The card's watts, which it has, are not offered here. A
  wireless mouse's battery is in `/sys/class/power_supply` and was not taken for the
  machine's. System Info has no Power table.

In `tasks`: what the machine draws on battery, and how much is left.

### Thermals

One temperature for the whole machine, and its chart. Its own Capabilities table calls
thermal sensors "degraded" on this machine. A temperature for each sensor exists (text).

In `tasks`: the processor's temperature against its limit, how often it slowed itself for
heat, each fan's speed, each drive's temperature, each card's. No chart.

### NPU

None on this machine, and its Capabilities table says unsupported.

## Processes

- **A tree** under two headings, Applications and Background processes, each with a count. A
  closed row shows the totals of everything under it.
- **Columns:** name, pid, status, user name, CPU, memory, disk read, disk write, threads,
  virtual, FDs, nice, command. Any of them sorts. They can be hidden and resized. CPU and
  memory cells are shaded by how large they are.
- **Status** is one of running, sleeping, stopped, suspended, zombie, not responding, exited.
- **Somebody else's process** has "Access denied" for disk, FDs and command.
- **Filter** by name, user or pid.
- **Process View menu:** process tree or flat, smooth CPU readings, show exited processes
  (they stay a moment as red rows), expand all, collapse all.
- **The pane for the selected row:** pid, parent, user, threads, CPU time, kernel time, user
  time, memory, peak memory, virtual, shared, swap, file descriptors, nice, cgroup, image path.
- **Right-click:**
  - Linux process details.
  - Terminate (SIGTERM), Force terminate (SIGKILL), End process tree, Force quit process
    tree. Each asks first, and works on several selected rows.
  - Suspend (SIGSTOP), Resume (SIGCONT).
  - Send signal: interrupt, hang up, terminate, stop, continue, kill.
  - Nice priority: normal (0), low (10), lowest (19).
  - Set affinity: all processors, or each one ticked.
  - Create process sample, a report of its threads' stacks. Kernel stacks need root (text).
  - Open file location, Search online, Copy process name.
  - Follow process.
  - Resource values: as values or as percentages.
- **Linux process details** is a dialog: CPU, memory, threads and status large, then
  everything in the pane and architecture, category, session, private memory, page faults,
  disk read and write rates, read and write operations, network, base priority. Then the
  command line, the environment as a table with a filter and Copy, and "open ports, sockets,
  and files", listed by kind.
- **Settings that change it:** hide kernel threads, list TMOG itself, and CPU in units of one
  core (100% is one core kept busy).

In `tasks`: apps, programs and processes, with CPU, wait, memory, disk and GPU. The pane has
pid, terminal, folder and command line. `x` asks, forces, pauses and lowers priority. Of the
status only `stuck` and `paused` are said, and the nice number only where it is above 0. No
user, thread count, open files, start time, CPU time, environment or affinity. Read and write
are one figure. No signal by name.

## System Info

A list of tables on the left, each two columns, property and value. A right-click copies a
row, a section or all of it, and exports one table or all of them as a text file (text).

- **Hardware Overview:** processor, logical processors, physical cores, sockets, memory,
  graphics, distribution, kernel, virtual machine, time since boot.
- **Processor:** model, logical processors, physical cores, sockets, base frequency, current
  frequency, L1, L2 and L3 cache, frequency driver, frequency governor, power preference,
  virtualization, virtual machine. NUMA nodes, performance and efficiency cores (text).
- **Memory:** physical memory, in use, available, cached, buffers, shared, kernel slab, swap
  in use, swap total, committed, commit limit, stall (PSI some, 10 s), page ins, page outs.
  Speed, form factor, populated and total slots where the table can be read (text).
- **Graphics,** for each card: description, bus, link, memory, memory in use, dedicated
  memory, shared memory, clock, maximum clock, power draw, temperature, utilization.
- **Storage,** for each drive: description, type, rotational, system disk, logical block
  size, scheduler, SMART and where it comes from, read since boot, written since boot,
  average response time, active time, read rate, write rate.
- **Power:** power source, system power, battery charge, charging, cycle count, condition.
- **Network,** for each interface: interface, type, state, hardware address, link speed, MTU,
  total received, total sent, receive rate, send rate.
- **Operating System:** distribution, kernel release, time since boot, processes, threads,
  load average over 1, 5 and 15 minutes, runnable tasks, total tasks, user sessions, services
  (how many, running, failed), startup items. Who it runs as, when elevated (text).
- **Native Providers,** its sources, each with state, last good sample, how long the sample
  took and a diagnostic: process, process network, system, disk, network, startup, services,
  sessions, GPU NVML, GPU DRM, sampling engine.
- **Capabilities,** each reading as supported, degraded, access denied or unsupported, with
  the reason, what it affects, what to do and a reference. On this machine:
  - Supported: disk capacity, GPU telemetry, hardware telemetry, installed apps, network
    interface, process telemetry, services, sessions, startup, storage SMART, system CPU,
    system CPU kernel times, system CPU logical processors, system memory.
  - Degraded: actions priority, resume, suspend and terminate (the reason given is how it
    checks a process is still the same one), disk performance, storage physical, thermal
    sensors.
  - Access denied: CPU power, network process, system memory hardware.
  - Unsupported: NPU telemetry, process grouping.
- **Snapshot:** sample number, schema version, sampled at, requested and actual interval,
  how many devices, how many sensors (14 and 186 here).

In `tasks`: `tasks --check` is the Capabilities table. None of the others.

## Startup apps

- The desktop's autostart entries: enabled, name, command. A filter, Enable / Disable, Run
  new task.
- **Pane:** the entry's file name, publisher, status, whether it is running, the program's
  file, size, modified, created, owner, permissions.
- **Right-click:** enable, disable, open file location, search online, copy command line.

In `tasks`: nothing.

## Users

- Each user: status, processes, CPU, memory. A row opens into the user's processes. A filter,
  Disconnect, Run new task.
- **Pane:** user, session, full name, UID, group, home, shell, administrator, status,
  processes, CPU, memory.
- **Right-click:** expand, disconnect, sign off, send message (a desktop notification),
  switch user account, manage user accounts, copy user name.
- **A row is a login session, not a user.** One user at a GNOME desktop was two rows, both
  under the user's name. The first was session 1, the user's own `systemd --user`, which
  nobody signed in to: 0 processes, CPU and memory "Unavailable". The second was the desktop:
  3 processes and 31.5 MB, on a machine running 665. A desktop's programs run under the
  user's manager and not in the session, so neither row counted them.

In `tasks`: nothing. `x` says when a process is another user's.

## Services

- Every unit: running, name, pid, description. A filter, Start / Stop, Run new task.
- **Pane:** unit name, display name, status, pid, description, unit file.
- **Right-click:** start, stop, restart, copy service name, search online, go to details
  (its process on the Processes page).
- It reads systemd, SysVinit, OpenRC and runit, and starts and stops only with systemd (text).

In `tasks`: a running service is an app in the list. Starting and stopping is
[`services`](https://github.com/roest1/services-tui).

## Settings and Colors

- **Appearance:** language, font, text size (100% to 200%), °C or °F, network rates in bytes
  or bits, the popout's mode, skin and opacity, frames a second, whether a process row lights
  up when it changes, Settings as a page or a floating panel.
- **Graphs:** a color for each kind of reading, dashed lines on the Summary chart, smooth
  curves, compress older history, by how much (15×), pixels a sample moves the chart (16).
- **General:** samples a second, the page it opens on, list TMOG itself, hide kernel threads,
  CPU in units of one core, check for updates on start.
- **Remote connections** (paid), **Global shortcut** (Ctrl+Shift+Esc, asked of the desktop),
  **Window management** (always on top, meters in the notification area), **About**.
- **Colors,** a panel of its own: light, dark or the system's, a tint for the meters (color,
  green, amber, blue, red, purple, mono), the color of the display lettering, saturation and
  glow, each out of 11.

## The paid pages, from their samples

- **Power & Freq:** a tree of every sensor with its value now and its lowest and highest
  since the page opened: each core's clock and their average, temperatures, powers, a card's
  clock and load, memory used, a drive's temperature. Also voltages, energy-performance
  levels, counters, S.M.A.R.T., throughput and thermal alerts (text).
- **Flight Recorder:** Live, Record and Replay over six charts: performance cores, GPU cores,
  neural engine, media engine, thermals, memory. A recording is played, paused and dragged
  through, and saved as a `.tmogtrace` file. `[` here goes back three minutes in memory.
- **Connections:** each socket: application, protocol, state, local end, remote end with its
  service, and how far it is exposed (loopback, local network, all interfaces, internet,
  local only). Filters: all, connected, listening, public, UDP, local. For the selected one:
  owners, UID, socket inode, since when, and a drawing of its route. The whole machine's
  traffic down and up. It covers its own network namespace, and says when socket owners could
  not be read (text).
- **Installed Apps:** counts for all, user and system. Each application: version, publisher,
  source (rpm, deb, Flatpak, Snap, AppImage or a bare desktop entry), scope, command, size,
  install date. Packages without a desktop entry on request. Uninstall, through the tool that
  installed it, with `pkexec` where that needs root; an AppImage goes to the trash (text).
- **Drivers:** every kernel module, with counts for all, loaded and out-of-tree, and the
  kernel memory they hold. Module, state (loaded, not loaded, built in), size, used by,
  version, source (in-tree, out-of-tree). Details add what it depends on, its file, and
  whether it is unsigned, proprietary or taints the kernel. It cannot unload one, and says
  that needs root (text).
- **Disk Space:** a scan of a folder or a mounted filesystem: used and free, largest files,
  largest folders, size by kind of file, as balls or blocks. Pause and stop. Finished scans
  are kept as a history.
- **Benchmarks:** CPU on one core and on all, GPU compute and graphics, disk read and write
  in a folder you choose, internet download and upload, and one score, 100 being a named
  reference laptop. A history of runs with notes.
- **Remote connections** (in Settings): an iPhone app shows this machine's Summary and
  Performance pages. Pairing compares a six-character code on both screens. It accepts local
  networks and a tailnet only, and is found through Avahi (text).
- **Video recording** (File menu): records one page to a video file while you work on
  another (text).

## Outside the window

- **Popout,** a small window of its own, off by default: six meters (CPU, GPU, disk, network,
  memory, temperature), a strip with a cell for each logical processor, and the top five
  processes by CPU. It sits on the desktop, floats, or stays above every window. How it is
  drawn is a skin, a JSON file ([tmog.org/skins.html](https://tmog.org/skins.html)).
- **Meters in the notification area,** one icon each, updating while the window is hidden.
  This desktop (GNOME) had no notification area.
- **Disk lights:** a light for each drive that flashes on activity, with a color and a flash
  duration.
- **Screensaver:** CPU, memory, graphics and disk load as a tunnel, OpenGL 3.3.

## Options its manual does not list

Its manual has `--reset-settings`, `--self-test`, `--screensaver` and
`--register-screensaver`. These are also taken:

| Option | What it did |
| --- | --- |
| `--capture=FILE` | Draws the window to a PNG and exits. Works with `QT_QPA_PLATFORM=offscreen`, so with no display. |
| `--page=NAME` | Opens on a page: `summary`, `performance`, `processes`, `system-info`, `startup`, `users`, `services`, `power-and-freq`, `flight-recorder`, `connections`, `installed-apps`, `drivers`, `disk-space`, `benchmarks`, `settings`. Without `--capture` it opens and exits. |
| `--device=NAME` | With the Performance page: `cpu`, `memory`, `disk`, `network`, `gpu`, `npu`, `energy`, `thermals`. One the machine lacks falls back to CPU. |
| `--system-info-category=NAME` | With System Info: `hardware-overview`, `processor`, `memory`, `graphics`, `storage`, `power`, `operating-system`, `providers`, `capabilities`, `snapshot`. One the machine lacks falls back to the first. |
| `--window-size=NAME` | `normal`, `narrow` or `wide`. |
| `--smoke` | Starts and exits 0, printing nothing. |
| `--record`, `--popout-skin=`, `--language`, `--system-color-scheme=`, `--system-contrast=` | Named in the binary and not tried. |
| `TMOG_NETWORK_LOG=FILE` | In the environment: every request, with its address, proxy, error and how long it took. |

A wrong value for any of the first five prints the valid ones. Settings are one JSON file,
`~/.config/TMOG/Task Manager TMOG/settings.json`.

## Where `tasks` says more

Seen on the same machine, in the same hour:

- **TMOG's tree is the process tree.** Every program started from a terminal was inside one
  row, and nearly every service inside one row named `systemd`. Applications held five rows
  and Background processes four, for some 640 processes. Its own Capabilities table says
  "process grouping: unsupported".
- **A row is named for what was run first.** A browser started through a shell script was
  listed as the shell, with the browser's gigabytes.
- **Nothing says who waits.** Pressure is one tile for the whole machine. No column is time
  spent ready to run, and the CPU half of the tile is the load average.
- **Nothing seen says the kernel ended a process for memory.**
- **A whole app cannot be made to give way,** only one process's nice value.
- **Going back in time is paid.**
- **It added every adapter's link speed together,** virtual ones included, and showed
  70 Gb/s for a laptop on Wi-Fi. `Machine::not_drives` exists for the same mistake with disks.
- **Its Thermals page is one number,** with no limit to compare it with.
- **A card with only its encoder busy reads as idle** (see "A card").

## Not seen

- A Wi-Fi adapter's own page, and a run as root.
- On the desktop: anything that takes a click, so the "Efficiency vs Performance" view, a
  card's chart for each engine, and the pane for a program on the card.
- Any paid page with real data, a recording, an exported text file, a process sample.
- A chart after more than a minute.

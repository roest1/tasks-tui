//! The `tasks` binary: a thin entry point.

use tasks::screen::Tasks;

fn main() -> std::io::Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => {
            // For the screenshots; see `shots/setup`.
            let tasks = match std::env::var_os("TASKS_WORLD") {
                Some(dir) => Tasks::of_a_world(dir.as_ref()),
                None => Tasks::of_this_machine(),
            };
            tui_core::app::run(Box::new(tasks))
        }
        Some("-h") | Some("--help") => {
            // Rust turns a closed pipe into a panic: `tasks --help | head`.
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            }
            println!("tasks          what is slow right now, and every program by its app");
            println!();
            println!("No flags and no root. The top line says whether anything is kept");
            println!("waiting, as the kernel measures it. An app opens into the programs");
            println!("running in it, and a program into its processes.");
            println!();
            println!("  cpu     100% is one CPU kept busy");
            println!("  wait    time ready to run with no CPU free");
            println!("  memory  its own, without what it shares with others");
            println!("  disk/s  read and written a second: an app's whole, a process's if yours");
            println!("  \u{2013}       not measured, which is not the same as 0");
            println!();
            println!("  j/k move \u{b7} h/l close/open, or across \u{b7} gg/G ends");
            println!("  enter open \u{b7} x end it, after asking \u{b7} s sort \u{b7} / filter \u{b7} ctrl-c quit");
            println!("  [ ] back and forth through the last three minutes, kept in memory only");
            println!();
            println!("  tasks --check   every reading once: measured, or missing and why");
            Ok(())
        }
        Some("--check") => {
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            }
            let cards = tasks::gpu::Cards::of_this_machine();
            let s = tasks::collect::Machine::this().sample();
            let found = tasks::check::Cards {
                nvidia: cards.nvidia(),
                amd: cards.amd(),
            };
            let (text, fine) = tasks::check::report(&tasks::check::lines(&s, &found));
            print!("{text}");
            std::process::exit(if fine { 0 } else { 1 });
        }
        Some(other) => {
            eprintln!("tasks: no such option: {other} (see tasks --help)");
            std::process::exit(2);
        }
    }
}

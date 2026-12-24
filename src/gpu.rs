//! What the graphics cards say, read without root.
//!
//! NVIDIA through its own library, NVML, which is looked for when the program
//! starts and not when it is built: the same binary runs where there is none.
//! AMD through the files its kernel driver keeps. Every card is listed; a
//! server's display chip is neither, and is not.

use crate::collect::Proc;
use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::enums::device::UsedGpuMemory;
use nvml_wrapper::{Device, Nvml};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    /// Percent of the time its busiest engine was doing something, which is
    /// how a program on it is counted too (`User::load`).
    pub load: Option<f64>,
    /// The engine `load` is the load of.
    pub engine: Engine,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub celsius: Option<f64>,
    pub watts: Option<f64>,
    pub watts_limit: Option<f64>,
    pub users: Vec<User>,
    /// Only our own processes show in `users`. The card's totals are whole.
    pub ours_only: bool,
}

/// A part of a card that is busy or idle by itself.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Engine {
    /// The one that draws and computes: what a card's load means anywhere else.
    #[default]
    Main,
    Encode,
    Decode,
}

impl Engine {
    /// What a card is doing when this is its busiest engine. `None` for the
    /// one a reader takes a card's load to be.
    pub fn doing(self) -> Option<&'static str> {
        match self {
            Engine::Main => None,
            Engine::Encode => Some("encoding video"),
            Engine::Decode => Some("decoding video"),
        }
    }
}

/// A card's load from what NVML says of each engine, in percent.
///
/// NVML's figure for the card is the main engine's alone: with one program
/// encoding video it was 3% while the encoder's was 100%, and the card read
/// as idle beside a program at 99% of it. Not measured where the main figure
/// is not: the others can only raise it. A tie goes to the main engine.
fn busiest(main: Option<u32>, encode: Option<u32>, decode: Option<u32>) -> (Option<f64>, Engine) {
    let Some(main) = main else {
        return (None, Engine::Main);
    };
    let mut most = (main, Engine::Main);
    for (load, engine) in [(encode, Engine::Encode), (decode, Engine::Decode)] {
        // The same nonsense as for a process that has just ended, below.
        if let Some(load) = load.filter(|l| *l <= 100 && *l > most.0) {
            most = (load, engine);
        }
    }
    (Some(most.0 as f64), most.1)
}

/// A process on a card.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct User {
    pub pid: i32,
    /// Of its busiest engine, which is how Windows counts it too: a program
    /// that only encodes video is using the card.
    pub load: Option<f64>,
    pub memory: Option<u64>,
}

/// The cards of this machine, with what has to be kept from one reading to the
/// next.
pub struct Cards {
    nvml: Result<Nvml, String>,
    /// NVML's own time of the last process sample seen, by card.
    seen: HashMap<u32, u64>,
    amd: Vec<Amd>,
}

struct Amd {
    name: String,
    device: PathBuf,
    /// Its PCI address, which is what a process's open file calls it.
    address: String,
    /// Nanoseconds each client has kept each engine busy, and when.
    was: Option<(Instant, Clients)>,
}

type Clients = HashMap<(String, String), u64>;

impl Cards {
    pub fn of_this_machine() -> Self {
        Self {
            nvml: Nvml::init().map_err(|e| e.to_string()),
            seen: HashMap::new(),
            amd: amd_cards(Path::new("/sys/class/drm")),
        }
    }

    pub fn sample(&mut self, procs: &[Proc]) -> Vec<Gpu> {
        let mut out = Vec::new();
        if let Ok(nvml) = &self.nvml {
            for i in 0..nvml.device_count().unwrap_or(0) {
                if let Ok(card) = nvml.device_by_index(i) {
                    out.push(nvidia(&card, self.seen.entry(i).or_default()));
                }
            }
        }
        for card in &mut self.amd {
            out.push(card.sample(procs));
        }
        number(&mut out);
        out
    }
}

impl Cards {
    /// How many NVIDIA cards its library sees, or why it could not be asked.
    pub fn nvidia(&self) -> Result<u32, String> {
        let nvml = self.nvml.as_ref().map_err(Clone::clone)?;
        nvml.device_count().map_err(|e| e.to_string())
    }

    pub fn amd(&self) -> usize {
        self.amd.len()
    }
}

/// Two of a kind are told apart by number.
fn number(cards: &mut [Gpu]) {
    let mut of: HashMap<String, usize> = HashMap::new();
    for c in cards.iter() {
        *of.entry(c.name.clone()).or_default() += 1;
    }
    of.retain(|_, n| *n > 1);
    let mut next: HashMap<String, usize> = HashMap::new();
    for c in cards {
        if of.contains_key(&c.name) {
            let n = next.entry(c.name.clone()).or_default();
            c.name = format!("{} #{n}", c.name);
            *n += 1;
        }
    }
}

fn nvidia(card: &Device, seen: &mut u64) -> Gpu {
    let name = card.name().unwrap_or_else(|_| "NVIDIA GPU".into());
    let (load, engine) = busiest(
        card.utilization_rates().ok().map(|u| u.gpu),
        card.encoder_utilization().ok().map(|u| u.utilization),
        card.decoder_utilization().ok().map(|u| u.utilization),
    );
    let memory = card.memory_info().ok();
    let mut users: BTreeMap<i32, User> = BTreeMap::new();
    let running = [
        card.running_graphics_processes(),
        card.running_compute_processes(),
    ];
    for p in running.into_iter().flatten().flatten() {
        let pid = p.pid as i32;
        let memory = match p.used_gpu_memory {
            UsedGpuMemory::Used(n) => Some(n),
            UsedGpuMemory::Unavailable => None,
        };
        // One that draws and computes is in both lists, with the same memory.
        let user = users.entry(pid).or_default();
        user.pid = pid;
        user.memory = user.memory.max(memory);
        // An idle card keeps no samples, and nobody is using it.
        user.load = load.filter(|l| *l == 0.0);
    }
    let mut samples = card.process_utilization_stats(*seen).unwrap_or_default();
    samples.sort_by_key(|s| s.timestamp);
    for s in samples {
        *seen = s.timestamp.max(*seen);
        if let Some(user) = users.get_mut(&(s.pid as i32)) {
            let busiest = s.sm_util.max(s.enc_util).max(s.dec_util);
            // The driver has been seen to answer with nonsense for a process
            // that has just ended.
            user.load = (busiest <= 100).then_some(busiest as f64);
        }
    }
    Gpu {
        name: short(&name),
        load,
        engine,
        memory_used: memory.as_ref().map(|m| m.used),
        memory_total: memory.as_ref().map(|m| m.total),
        celsius: card
            .temperature(TemperatureSensor::Gpu)
            .ok()
            .map(|t| t as f64),
        watts: card.power_usage().ok().map(|mw| mw as f64 / 1000.0),
        watts_limit: card
            .enforced_power_limit()
            .ok()
            .map(|mw| mw as f64 / 1000.0),
        users: users.into_values().collect(),
        ours_only: false,
    }
}

/// `NVIDIA GeForce RTX 4070 SUPER` in a column that has to hold numbers too.
fn short(name: &str) -> String {
    let name = name.trim().trim_start_matches("NVIDIA ");
    name.trim_start_matches("GeForce ").into()
}

fn amd_cards(drm: &Path) -> Vec<Amd> {
    let Ok(dir) = fs::read_dir(drm) else {
        return Vec::new();
    };
    let mut cards: Vec<Amd> = dir
        .flatten()
        .filter(|e| {
            // `card1` is a card, and `card1-HDMI-A-1` a socket on it.
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name.strip_prefix("card").unwrap_or_default();
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
        })
        .map(|e| e.path().join("device"))
        .filter(|d| word(&d.join("vendor")).as_deref() == Some("0x1002"))
        .filter(|d| d.join("gpu_busy_percent").exists())
        .filter_map(|d| {
            let address = fs::canonicalize(&d).ok()?;
            Some(Amd {
                name: built_in(&fs::read_to_string("/proc/cpuinfo").unwrap_or_default())
                    .unwrap_or_else(|| "AMD GPU".into()),
                address: address.file_name()?.to_string_lossy().into_owned(),
                device: d,
                was: None,
            })
        })
        .collect();
    cards.sort_by(|a, b| a.address.cmp(&b.address));
    cards
}

/// The name of graphics that are part of the processor, which only the
/// processor's own name gives: `AMD Ryzen 7 … w/ Radeon 780M`.
fn built_in(cpuinfo: &str) -> Option<String> {
    let model = cpuinfo.lines().find(|l| l.starts_with("model name"))?;
    let name = model.split(" w/ ").nth(1)?.trim();
    Some(name.trim_end_matches(" Graphics").into())
}

impl Amd {
    fn sample(&mut self, procs: &[Proc]) -> Gpu {
        let number = |file: &str| word(&self.device.join(file))?.parse::<u64>().ok();
        let sum = |a: &str, b: &str| Some(number(a)? + number(b).unwrap_or(0));
        let sensor = |file: &str| {
            let dir = fs::read_dir(self.device.join("hwmon")).ok()?;
            dir.flatten()
                .find_map(|e| word(&e.path().join(file))?.parse::<f64>().ok())
        };
        let mut card = Gpu {
            name: self.name.clone(),
            load: number("gpu_busy_percent").map(|n| n as f64),
            engine: Engine::Main,
            // Graphics in the processor borrow the machine's memory (GTT), and
            // keep little of their own.
            memory_used: sum("mem_info_vram_used", "mem_info_gtt_used"),
            memory_total: sum("mem_info_vram_total", "mem_info_gtt_total"),
            celsius: sensor("temp1_input").map(|t| t / 1000.0),
            watts: sensor("power1_average")
                .or_else(|| sensor("power1_input"))
                .map(|uw| uw / 1e6),
            watts_limit: sensor("power1_cap").map(|uw| uw / 1e6),
            users: Vec::new(),
            ours_only: true,
        };
        let at = Instant::now();
        let mut now = Clients::new();
        let mut taken = HashSet::new();
        for p in procs.iter().filter(|p| !p.kernel) {
            let open = open_on(&self.address, p.id.0);
            let mut busy: HashMap<String, u64> = HashMap::new();
            let mut memory = 0;
            let mut any = false;
            for c in open {
                // A file handed from one process to another is one client.
                if !taken.insert(c.id.clone()) {
                    continue;
                }
                any = true;
                memory += c.memory;
                for (engine, ns) in c.engines {
                    let key = (c.id.clone(), engine.clone());
                    let before = self.was.as_ref().and_then(|(_, w)| w.get(&key));
                    *busy.entry(engine).or_default() += ns.saturating_sub(*before.unwrap_or(&ns));
                    now.insert(key, ns);
                }
            }
            if any {
                let secs = self
                    .was
                    .as_ref()
                    .map(|(t, _)| at.duration_since(*t).as_secs_f64());
                let most = busy.values().max().copied().unwrap_or(0) as f64;
                card.users.push(User {
                    pid: p.id.0,
                    load: secs.filter(|s| *s > 0.0).map(|s| most / 1e9 / s * 100.0),
                    memory: Some(memory),
                });
            }
        }
        self.was = Some((at, now));
        card
    }
}

#[derive(Debug, Default, PartialEq)]
struct Client {
    id: String,
    engines: Vec<(String, u64)>,
    memory: u64,
}

/// What process `pid` has open on the card at `address`.
fn open_on(address: &str, pid: i32) -> Vec<Client> {
    let dir = PathBuf::from(format!("/proc/{pid}"));
    let Ok(files) = fs::read_dir(dir.join("fd")) else {
        return Vec::new();
    };
    files
        .flatten()
        .filter(|f| fs::read_link(f.path()).is_ok_and(|to| to.starts_with("/dev/dri")))
        .filter_map(|f| fs::read_to_string(dir.join("fdinfo").join(f.file_name())).ok())
        .filter_map(|text| client(&text, address))
        .collect()
}

/// The kernel's `drm-*` lines for an open graphics file.
fn client(fdinfo: &str, address: &str) -> Option<Client> {
    let mut c = Client::default();
    let mut here = false;
    for line in fdinfo.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let mut words = value.split_whitespace();
        let first = words.next().unwrap_or_default();
        let number: u64 = first.parse().unwrap_or(0);
        if key == "drm-pdev" {
            here = value.trim() == address;
        } else if key == "drm-client-id" {
            c.id = first.into();
        } else if let Some(engine) = key.strip_prefix("drm-engine-") {
            if words.next() == Some("ns") {
                c.engines.push((engine.into(), number));
            }
        } else if matches!(key, "drm-resident-vram" | "drm-resident-gtt") {
            c.memory += number
                * match words.next() {
                    Some("KiB") => 1 << 10,
                    Some("MiB") => 1 << 20,
                    _ => 1,
                };
        }
    }
    (here && !c.id.is_empty()).then_some(c)
}

fn word(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|t| t.trim().to_string())
}

/// The cards of a made-up machine, from a file shots/setup writes: a line
/// `card|NAME|LOAD|USED|TOTAL|CELSIUS|WATTS|LIMIT`, and under it one
/// `user|PID|LOAD|MEMORY` for each process. Memory is in MB. A ninth field,
/// `encode` or `decode`, says the load is that engine's.
pub fn made_up(file: &Path) -> Vec<Gpu> {
    let mut out: Vec<Gpu> = Vec::new();
    for line in fs::read_to_string(file).unwrap_or_default().lines() {
        let f: Vec<&str> = line.split('|').collect();
        let number = |i: usize| f.get(i).and_then(|n| n.parse::<f64>().ok());
        let mb = |i: usize| number(i).map(|n| n as u64 * (1 << 20));
        match f[0] {
            "card" => out.push(Gpu {
                name: f.get(1).copied().unwrap_or_default().into(),
                load: number(2),
                memory_used: mb(3),
                memory_total: mb(4),
                celsius: number(5),
                watts: number(6),
                watts_limit: number(7),
                engine: match f.get(8).copied() {
                    Some("encode") => Engine::Encode,
                    Some("decode") => Engine::Decode,
                    _ => Engine::Main,
                },
                ..Gpu::default()
            }),
            "user" => {
                if let Some(card) = out.last_mut() {
                    card.users.push(User {
                        pid: number(1).unwrap_or(0.0) as i32,
                        load: number(2),
                        memory: mb(3),
                    });
                }
            }
            _ => {}
        }
    }
    number(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_of_a_kind_are_numbered_and_one_is_not() {
        let card = |name: &str| Gpu {
            name: name.into(),
            ..Gpu::default()
        };
        let mut cards = [card("A"), card("B"), card("A")];
        number(&mut cards);
        assert_eq!(cards.map(|c| c.name), ["A #0", "B", "A #1"]);
        assert_eq!(short("NVIDIA GeForce RTX 4070 SUPER"), "RTX 4070 SUPER");
        assert_eq!(short("NVIDIA RTX 6000 Ada"), "RTX 6000 Ada");
    }

    #[test]
    fn a_card_is_as_busy_as_its_busiest_engine() {
        // What an RTX 4070 SUPER said with one program encoding video.
        assert_eq!(
            busiest(Some(3), Some(100), Some(0)),
            (Some(100.0), Engine::Encode)
        );
        assert_eq!(
            busiest(Some(5), Some(0), Some(40)),
            (Some(40.0), Engine::Decode)
        );
        assert_eq!(
            busiest(Some(50), Some(50), Some(20)),
            (Some(50.0), Engine::Main)
        );
        // A card with no video engines, or a driver that will not say.
        assert_eq!(busiest(Some(7), None, None), (Some(7.0), Engine::Main));
        assert_eq!(
            busiest(Some(7), Some(4_000_000), None),
            (Some(7.0), Engine::Main)
        );
        assert_eq!(busiest(None, Some(100), Some(0)), (None, Engine::Main));
    }

    #[test]
    fn an_open_file_says_what_it_used_and_on_which_card() {
        let text = "pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t42\n\
            drm-pdev:\t0000:c4:00.0\ndrm-resident-vram:\t2048 KiB\n\
            drm-resident-gtt:\t1 MiB\ndrm-total-vram:\t9999 KiB\n\
            drm-engine-gfx:\t500 ns\ndrm-engine-capacity-gfx:\t2\ndrm-engine-enc:\t70 ns\n";
        let c = client(text, "0000:c4:00.0").unwrap();
        assert_eq!((c.id.as_str(), c.memory), ("42", 3 << 20));
        assert_eq!(c.engines, [("gfx".into(), 500), ("enc".into(), 70)]);
        assert_eq!(client(text, "0000:01:00.0"), None);
        assert_eq!(client("pos:\t0\nflags:\t02\n", "0000:c4:00.0"), None);
    }

    #[test]
    fn graphics_in_the_processor_go_by_its_name() {
        let of = |model: &str| built_in(&format!("processor\t: 0\nmodel name\t: {model}\n"));
        assert_eq!(
            of("AMD Ryzen 7 7840U w/ Radeon 780M Graphics").as_deref(),
            Some("Radeon 780M")
        );
        assert_eq!(of("Some CPU"), None);
    }

    /// On any machine, with or without a card, and twice, because a load is a
    /// difference.
    #[test]
    fn it_reads_whatever_cards_there_are() {
        let procs = crate::collect::Machine::this().sample().procs;
        let mut cards = Cards::of_this_machine();
        let first = cards.sample(&procs).len();
        let again = cards.sample(&procs);
        assert_eq!(first, again.len());
        for card in again {
            assert!(!card.name.is_empty());
            assert!(card.load.is_none_or(|l| (0.0..=100.0).contains(&l)));
        }
    }
}

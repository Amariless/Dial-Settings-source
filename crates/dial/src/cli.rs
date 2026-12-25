//! `dial <command>`: everything the window does, for scripts and debugging.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use dial_core::backend::{command, dbus};
use dial_core::descriptor::OptionsFrom;
use dial_core::engine::options_of;
use dial_core::value::plain;
use dial_core::{Descriptor, Engine, Event, Kind, Paths, Reading, Ref, Request, Service, guard, options, provider};
use serde_json::Value;

type Res = Result<(), Box<dyn std::error::Error>>;

pub const HOLD_SECONDS: u64 = 20;

/// This program, for the processes that outlive the window. The files inside
/// an AppImage go away when it closes, so there it is the AppImage.
/// The variables may also come from another AppImage that opened this one.
pub fn myself() -> Option<String> {
    let me = std::env::current_exe().ok()?;
    let inside = std::env::var_os("APPDIR").is_some_and(|d| !d.is_empty() && me.starts_with(d));
    let image = std::env::var_os("APPIMAGE").filter(|_| inside);
    Some(image.unwrap_or(me.into()).to_string_lossy().into_owned())
}

/// Stops KDE from acting on shortcuts while new keys are being pressed. If
/// this program dies meanwhile, another process of ours lets them go.
pub fn hold_shortcuts(on: bool) {
    if on {
        let Some(me) = myself() else { return };
        let argv = [me, "release-shortcuts".into()];
        if command::launch_apart(&argv).is_err() {
            return;
        }
    }
    let _ = dbus::call(
        "org.kde.kglobalaccel",
        "/kglobalaccel",
        "org.kde.KGlobalAccel.blockGlobalShortcuts",
        &[format!("bool:{on}")],
    );
}

#[derive(Subcommand)]
pub enum Cmd {
    /// List apps, or the settings of one app with their current values.
    List {
        app: Option<String>,
        /// Include config files nobody described.
        #[arg(long)]
        all: bool,
    },
    /// Print the organization: topics, pages and how much each one holds.
    Nav {
        /// Also print every setting.
        #[arg(long)]
        full: bool,
    },
    /// Search every setting.
    Search { query: Vec<String> },
    /// Print a setting's current value. SETTING is "app/setting".
    Get { setting: String },
    /// Change a setting. VALUE is read as JSON when possible (true, 12, "x").
    Set { setting: String, value: String },
    /// Go back to the program's own default.
    Reset { setting: String },
    /// Revert the most recent change.
    Undo,
    /// Show recent changes.
    History {
        #[arg(short, default_value_t = 20)]
        n: usize,
    },
    /// Show everything known about a setting, as TOML.
    Show { setting: String },
    /// List the choices of a setting, or of a built-in list ("fonts").
    Options { what: Option<String> },
    /// Validate a descriptor file and read every value it points at.
    Check { file: PathBuf },
    /// Print problems found in descriptors and overlays.
    Doctor,
    /// Print the JSON Schema for "descriptor" (default) or "overlay" files.
    Schema {
        #[arg(default_value = "descriptor")]
        which: String,
    },
    /// Print data/plasma.tsv from the unpacked systems in these folders.
    #[command(hide = true)]
    Known { roots: Vec<PathBuf> },
    /// Wait for an answer to the last risky change, and revert it if this
    /// program was the only one left to do it.
    #[command(hide = true)]
    Guard,
    /// Gives the global shortcuts back after a while (see `hold_shortcuts`).
    #[command(hide = true)]
    ReleaseShortcuts,
    /// Load everything like the window does and report the timings.
    Bench,
}

fn engine() -> Engine {
    Engine::load(Paths::from_env())
}

/// Settings from discovered files only exist after the second scan.
fn engine_for(r: &Ref) -> Engine {
    let mut e = engine();
    if e.snapshot().app(&r.app).is_err() {
        e.rescan(true);
    }
    e
}

fn parse(s: &str) -> Result<Ref, String> {
    Ref::parse(s).ok_or_else(|| format!("'{s}' should look like app/setting"))
}

fn show(v: Option<&Value>) -> String {
    v.map_or_else(|| "(unknown)".into(), plain)
}

fn describe(r: &dial_core::Result<Reading>) -> String {
    match r {
        Err(e) => format!("ERROR {e}"),
        Ok(r) => {
            let mark = if r.locked {
                " [locked]"
            } else if r.modified() {
                " *"
            } else {
                ""
            };
            show(r.effective()) + mark
        }
    }
}

pub fn run(cmd: Cmd) -> Res {
    match cmd {
        Cmd::List { app: None, all } => {
            let mut e = engine();
            if all {
                e.rescan(true);
            }
            for a in &e.snapshot().apps {
                let state = if a.available() {
                    String::new()
                } else {
                    format!("  [{}]", a.missing.join(", "))
                };
                let cat = format!("{:?}", a.merged.app.category).to_lowercase();
                println!(
                    "{cat:<11} {:<38} {} ({}){state}",
                    a.id(),
                    a.merged.app.name,
                    a.visible().count()
                );
            }
        }
        Cmd::List { app: Some(id), .. } => {
            let e = engine_for(&Ref::new(&id, ""));
            let snap = e.snapshot();
            let refs: Vec<Ref> = snap.app(&id)?.visible().map(|s| Ref::new(&id, &s.id)).collect();
            for (r, v) in refs.iter().zip(snap.read(&refs)) {
                let title = &snap.setting(r)?.1.title;
                println!("{:<46} {:<44} {}", r.setting, title, describe(&v));
            }
        }
        Cmd::Nav { full } => {
            let snap = engine().snapshot();
            for t in &snap.nav.topics {
                println!(
                    "{} [{}] ({})",
                    t.title,
                    t.group,
                    t.pages.iter().map(|p| p.items().count()).sum::<usize>()
                );
                for p in &t.pages {
                    println!("  {} ({})", p.title, p.items().count());
                    for sec in p.sections.iter().filter(|_| full) {
                        println!("    — {}", sec.title.as_deref().unwrap_or(""));
                        for i in &sec.items {
                            let (r, s) = (&i.at, snap.setting(&i.at)?.1);
                            let mark = if s.advanced { "· " } else { "" };
                            let pad = "  ".repeat(i.depth as usize);
                            println!("    {pad}{mark}{} [{:?}] {}/{}", s.title, s.kind, r.app, r.setting);
                        }
                    }
                }
            }
        }
        Cmd::Search { query } => {
            let mut e = engine();
            e.rescan(true);
            let snap = e.snapshot();
            for r in snap.search(&query.join(" "), 60) {
                println!(
                    "{:<60} {}",
                    format!("{}/{}", r.app, r.setting),
                    snap.setting(&r)?.1.title
                );
            }
        }
        Cmd::Get { setting } => {
            let r = parse(&setting)?;
            println!("{}", show(engine_for(&r).read(&r)?.effective()));
        }
        Cmd::Set { setting, value } => {
            let r = parse(&setting)?;
            let v = serde_json::from_str(&value).unwrap_or(Value::String(value));
            write(&r, Some(v))?;
        }
        Cmd::Reset { setting } => write(&parse(&setting)?, None)?,
        Cmd::Undo => {
            let mut e = engine();
            // The change may belong to a discovered file.
            if let Some(last) = e.history.last_undoable().map(|l| l.app.clone())
                && e.snapshot().app(&last).is_err()
            {
                e.rescan(true);
            }
            let (entry, rep) = e.undo()?;
            println!(
                "{}/{}: {} -> {}",
                entry.app,
                entry.setting,
                show(entry.new.as_ref()),
                show(entry.old.as_ref())
            );
            rep.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
        }
        Cmd::History { n } => {
            for e in engine().history.entries().iter().rev().take(n) {
                let tag = if e.undo_of.is_some() { " (undo)" } else { "" };
                println!(
                    "{}/{}: {} -> {}{tag}",
                    e.app,
                    e.setting,
                    show(e.old.as_ref()),
                    show(e.new.as_ref())
                );
            }
        }
        Cmd::Show { setting } => {
            let r = parse(&setting)?;
            let e = engine_for(&r);
            let snap = e.snapshot();
            print!("{}", toml::to_string_pretty(snap.setting(&r)?.1)?);
            println!("\n# now: {}", describe(&e.read(&r)));
        }
        Cmd::Options { what: None } => options::BUILTIN.iter().for_each(|(n, d)| println!("{n:<18} {d}")),
        Cmd::Options { what: Some(w) } => {
            let list = match Ref::parse(&w).filter(|_| !w.contains(':')) {
                Some(r) => options_of(engine_for(&r).snapshot().setting(&r)?.1),
                None => options::resolve(&OptionsFrom::Builtin(w))?,
            };
            list.iter()
                .for_each(|o| println!("{:<40} {}", plain(&o.value), o.label));
        }
        Cmd::Check { file } => check(&file)?,
        Cmd::Doctor => {
            let snap = engine().snapshot();
            snap.problems.iter().for_each(|p| println!("{p}"));
            let mut bad = 0;
            for a in snap.apps.iter().filter(|a| a.shown()) {
                // Problems only show once the layers are combined.
                a.merged.problems().iter().for_each(|p| println!("{}: {p}", a.id()));
                let refs: Vec<Ref> = a.visible().map(|s| Ref::new(a.id(), &s.id)).collect();
                for (r, v) in refs.iter().zip(snap.read(&refs)) {
                    let s = snap.setting(r)?.1;
                    let text = v.as_ref().ok().and_then(Reading::effective);
                    let odd = match s.kind {
                        _ if v.is_err() => true,
                        Kind::Bool => text.is_some_and(|v| !v.is_boolean()),
                        Kind::Int | Kind::Float => text.is_some_and(|v| !v.is_number()),
                        Kind::Enum => text.is_some_and(|v| {
                            !plain(v).is_empty() && dial_core::value::find_option(&options_of(s), v).is_none()
                        }),
                        _ => false,
                    };
                    if odd {
                        bad += 1;
                        println!("{}/{} ({:?}): {}", r.app, r.setting, s.kind, describe(&v));
                    }
                }
            }
            println!(
                "{} problem(s), {bad} value(s) that don't fit their control",
                snap.problems.len()
            );
        }
        Cmd::Schema { which } => {
            let schema = if which == "overlay" {
                dial_core::overlay_schema()
            } else {
                dial_core::descriptor_schema()
            };
            println!("{}", serde_json::to_string_pretty(&schema)?);
        }
        Cmd::Known { roots } => {
            let one = |root: &PathBuf| {
                let v = guard::plasma_version(root).ok_or_else(|| format!("{}: no Plasma", root.display()))?;
                Ok((v, provider::run_all(root)))
            };
            let all: Result<Vec<_>, String> = roots.iter().map(one).collect();
            print!("{}", guard::Known::table(&all?));
        }
        Cmd::ReleaseShortcuts => {
            std::thread::sleep(std::time::Duration::from_secs(HOLD_SECONDS));
            hold_shortcuts(false);
        }
        Cmd::Guard => {
            let paths = Paths::from_env();
            // Gone once answered or reverted by the window.
            while dial_core::engine::pending(&paths).exists() {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if dial_core::engine::overdue(&paths).is_some() {
                    engine().recover();
                    break;
                }
            }
        }
        Cmd::Bench => bench(),
    }
    Ok(())
}

fn write(r: &Ref, value: Option<Value>) -> Res {
    let mut e = engine_for(r);
    let rep = e.write(r, value)?;
    if rep.confirm {
        // Asked for by hand, and nobody here to answer: left alone, the next
        // window to open would take it back.
        e.settle();
    }
    if rep.entry.is_none() {
        println!("unchanged");
    }
    rep.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    Ok(())
}

fn check(file: &Path) -> Res {
    let d = Descriptor::from_toml(&std::fs::read_to_string(file)?)?;
    let problems = d.problems();
    problems.iter().for_each(|p| println!("problem: {p}"));
    let dir = std::env::temp_dir().join(format!("dial-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(file, dir.join("descriptor.toml"))?;
    let e = Engine::load(Paths {
        descriptor_dirs: vec![dir.clone()],
        config_dir: dir.clone(),
        state_dir: dir.clone(),
        cache_dir: dir.clone(),
        watch: Vec::new(),
        providers: false,
        root: "/".into(),
        guardian: Vec::new(),
    });
    let _ = std::fs::remove_dir_all(&dir);
    let snap = e.snapshot();
    let app = snap.app(&d.app.id)?;
    app.missing.iter().for_each(|m| println!("not available here: {m}"));
    let refs: Vec<Ref> = d.setting.iter().map(|s| Ref::new(&d.app.id, &s.id)).collect();
    let mut failed = 0;
    for (r, v) in refs.iter().zip(snap.read(&refs)) {
        failed += v.is_err() as usize;
        println!(
            "{} {:<36} {}",
            if v.is_err() { "FAIL" } else { "ok  " },
            r.setting,
            describe(&v)
        );
    }
    if problems.is_empty() && failed == 0 {
        println!("descriptor OK");
        return Ok(());
    }
    Err(format!("{} problem(s), {failed} unreadable setting(s)", problems.len()).into())
}

fn bench() {
    let start = std::time::Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    let service = Service::start(Paths::from_env(), move |e| drop(tx.send((e, start.elapsed()))));
    let mut catalogs = 0;
    let mut waiting = 0;
    while let Ok((e, at)) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
        let ms = at.as_millis();
        match e {
            Event::Catalog(s) => {
                catalogs += 1;
                let n: usize = s
                    .nav
                    .topics
                    .iter()
                    .flat_map(|t| &t.pages)
                    .map(|p| p.items().count())
                    .sum();
                println!("{ms:>5} ms  catalog {catalogs}: {} apps, {n} settings", s.apps.len());
                if catalogs == 1 {
                    waiting = s.nav.topics[0].pages[0].items().count();
                    service.send(Request::Read(s.nav.topics[0].pages[0].refs()));
                }
                let t = std::time::Instant::now();
                let hits = s.search("color", 200).len();
                println!(
                    "          search 'color': {hits} results in {:.1} ms",
                    t.elapsed().as_secs_f64() * 1e3
                );
            }
            Event::Values(v) => {
                waiting = waiting.saturating_sub(v.len());
                println!("{ms:>5} ms  first page: {} values", v.len());
            }
            Event::Ready => {
                println!("{ms:>5} ms  full scan done");
                if waiting == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}

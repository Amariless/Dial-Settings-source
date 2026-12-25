//! The engine on its own thread. The UI sends requests and gets events, so a
//! slow disk, a password prompt or a stuck command never freezes the window.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use serde_json::Value;

use crate::descriptor::{EnumOption, Format};
use crate::engine::{Engine, Paths, Scan, Snapshot, options_of, scan};
use crate::error::Error;
use crate::fsutil::{expand, real_target};
use crate::guard::Lock;
use crate::nav::Ref;
use crate::overlay::Overlay;
use crate::reader::Reading;

/// Time to keep or revert a change that could leave the screen unusable.
pub const CONFIRM_SECONDS: u64 = 15;

pub enum Request {
    /// Values for these settings; answered with one or two `Values`.
    Read(Vec<Ref>),
    Options(Ref),
    Write(Ref, Option<Value>),
    /// Several settings as one change; the first names it.
    WriteAll(Vec<(Ref, Option<Value>)>),
    Undo,
    /// Keep (true) or revert (false) the change waiting for confirmation.
    Confirm(bool),
    SaveOverlay(String, Box<Overlay>),
    Rescan,
    #[doc(hidden)]
    FilesChanged,
    #[doc(hidden)]
    Scanned(Box<Scan>),
    #[doc(hidden)]
    Stop,
}

pub type Values = Vec<(Ref, Result<Reading, String>)>;

pub enum Event {
    /// The catalog changed (start, rescan, overlay edits).
    Catalog(Arc<Snapshot>),
    /// A full scan ended; changes made outside are noticed from now on.
    Ready,
    Values(Values),
    Options(Ref, Vec<EnumOption>),
    Written {
        target: Ref,
        error: Option<String>,
        warnings: Vec<String>,
        undone: bool,
    },
    /// A risky change was applied; it reverts unless confirmed.
    ConfirmNeeded {
        target: Ref,
        seconds: u64,
    },
    ConfirmDone {
        reverted: bool,
    },
    /// Whether there is something to undo.
    CanUndo(bool),
    /// Config files changed outside the app: values on screen may be old.
    FilesChanged,
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// Handle for the UI. Dropping it stops the service, after reverting a
/// change that was still waiting for confirmation.
pub struct Service {
    tx: Sender<Request>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.send(Request::Stop);
        let _ = self.thread.take().map(|t| t.join());
    }
}

impl Service {
    /// Starts loading right away; the first event is `Catalog`.
    pub fn start(paths: Paths, sink: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        let loopback = tx.clone();
        let sink: Sink = Arc::new(sink);
        let thread = std::thread::Builder::new()
            .name("dial-service".into())
            .spawn(move || run(paths, rx, loopback, sink))
            .expect("threads are available");
        Service {
            tx,
            thread: Some(thread),
        }
    }

    pub fn send(&self, r: Request) {
        // The thread only ends with the program.
        let _ = self.tx.send(r);
    }
}

fn run(paths: Paths, rx: Receiver<Request>, tx: Sender<Request>, sink: Sink) {
    let mut engine = Engine::load_cached(paths);
    let recovered = engine.recover();
    sink(Event::Catalog(engine.snapshot()));
    sink(Event::CanUndo(engine.history.last_undoable().is_some()));
    if let Some((r, done)) = recovered {
        // Now somebody knows, even if it failed.
        engine.settle();
        report(&engine, &sink, r, done.map(|d| d.warnings), true);
    }
    // The real scan, including the rest of ~/.config, runs on the side.
    let start_scan = |paths: Paths, tx: Sender<Request>| {
        std::thread::spawn(move || tx.send(Request::Scanned(Box::new(scan(&paths, true)))));
    };
    start_scan(engine.paths.clone(), tx.clone());
    let mut watcher = None;

    // (journal id, target, deadline) of the change waiting for a yes.
    let mut pending: Option<Pending> = None;
    loop {
        let req = match &pending {
            None => match rx.recv() {
                Ok(r) => r,
                Err(_) => return,
            },
            Some((.., deadline)) => match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(r) => r,
                Err(RecvTimeoutError::Timeout) => Request::Confirm(false),
                Err(RecvTimeoutError::Disconnected) => Request::Stop,
            },
        };
        match req {
            Request::Stop => {
                // The window closed with the question open: play it safe.
                if let Some((id, ..)) = pending {
                    let _ = engine.revert(id);
                }
                return;
            }
            Request::Read(refs) => read(engine.snapshot(), refs, sink.clone()),
            Request::Options(r) => {
                let (snap, sink) = (engine.snapshot(), sink.clone());
                std::thread::spawn(move || {
                    if let Ok((_, s)) = snap.setting(&r) {
                        let v = options_of(s);
                        sink(Event::Options(r, v));
                    }
                });
            }
            Request::Write(target, value) => {
                // A second change settles the first one.
                if pending.take().is_some() {
                    engine.settle();
                    sink(Event::ConfirmDone { reverted: false });
                }
                let res = engine.write(&target, value);
                pending = ask(&res, &target, &sink);
                // KDE was updated under our feet: look at it again.
                if matches!(&res, Err(Error::Locked(Lock::Changed | Lock::Gone))) {
                    start_scan(engine.paths.clone(), tx.clone());
                }
                report(&engine, &sink, target, res.map(|r| r.warnings), false);
            }
            Request::WriteAll(list) => {
                let Some((target, _)) = list.first().cloned() else {
                    continue;
                };
                if pending.take().is_some() {
                    engine.settle();
                    sink(Event::ConfirmDone { reverted: false });
                }
                let res = engine.write_all(list);
                pending = ask(&res, &target, &sink);
                report(&engine, &sink, target, res.map(|r| r.warnings), false);
            }
            Request::Undo => {
                if pending.take().is_some() {
                    engine.settle();
                    sink(Event::ConfirmDone { reverted: true });
                }
                match engine.undo() {
                    Ok((e, rep)) => report(&engine, &sink, Ref::new(e.app, e.setting), Ok(rep.warnings), true),
                    Err(e) => report(&engine, &sink, Ref::new("", ""), Err(e), true),
                }
            }
            Request::Confirm(keep) => {
                if let Some((id, target, _)) = pending.take() {
                    if keep {
                        engine.settle();
                    } else {
                        let res = engine.revert(id).map(|(_, r)| r.warnings);
                        // If it failed, the user is about to read it.
                        engine.settle();
                        report(&engine, &sink, target, res, true);
                    }
                    sink(Event::ConfirmDone { reverted: !keep });
                }
            }
            Request::SaveOverlay(app, ov) => {
                let res = engine.save_overlay(&app, *ov).map(|()| Vec::new());
                if res.is_ok() {
                    sink(Event::Catalog(engine.snapshot()));
                } else {
                    report(&engine, &sink, Ref::new(app, ""), res, false);
                }
            }
            Request::Rescan => start_scan(engine.paths.clone(), tx.clone()),
            Request::Scanned(found) => {
                let before = engine.snapshot();
                engine.adopt(*found);
                let now = engine.snapshot();
                if !now.same(&before) {
                    sink(Event::Catalog(now.clone()));
                }
                watcher = watch(&now, &engine.paths, &tx);
                sink(Event::Ready);
            }
            Request::FilesChanged => {
                // Editors and KDE save in bursts: wait for them to finish.
                std::thread::sleep(Duration::from_millis(120));
                if let Some(w) = &watcher {
                    w.1.store(false, std::sync::atomic::Ordering::Release);
                }
                sink(Event::FilesChanged);
            }
        }
    }
}

type Pending = (u128, Ref, Instant);

/// Starts the countdown if the change is one of the risky ones.
fn ask(res: &crate::Result<crate::engine::WriteReport>, target: &Ref, sink: &Sink) -> Option<Pending> {
    let rep = res.as_ref().ok().filter(|r| r.confirm)?;
    sink(Event::ConfirmNeeded {
        target: target.clone(),
        seconds: CONFIRM_SECONDS,
    });
    let end = Instant::now() + Duration::from_secs(CONFIRM_SECONDS);
    Some((rep.entry?, target.clone(), end))
}

fn report(engine: &Engine, sink: &Sink, target: Ref, res: crate::Result<Vec<String>>, undone: bool) {
    let (error, warnings) = match res {
        Ok(w) => (None, w),
        Err(e) => (Some(e.to_string()), Vec::new()),
    };
    sink(Event::Written {
        target,
        error,
        warnings,
        undone,
    });
    sink(Event::CanUndo(engine.history.last_undoable().is_some()));
}

/// Files answer at once; commands follow when they finish.
fn read(snap: Arc<Snapshot>, refs: Vec<Ref>, sink: Sink) {
    std::thread::spawn(move || {
        let slow = |r: &Ref| {
            snap.setting(r).is_ok_and(|(a, s)| {
                a.merged
                    .source_for(s)
                    .is_some_and(|x| matches!(x.format, Format::Command | Format::Dbus | Format::Gsettings))
            })
        };
        let (late, now): (Vec<Ref>, Vec<Ref>) = refs.into_iter().partition(slow);
        for part in [now, late].into_iter().filter(|p| !p.is_empty()) {
            let values = snap.read(&part).into_iter().map(|r| r.map_err(|e| e.to_string()));
            sink(Event::Values(part.iter().cloned().zip(values).collect()));
        }
    });
}

/// Half-written files of editors and of our own atomic writes.
fn is_temporary(p: &std::path::Path) -> bool {
    p.extension().is_none_or(|x| x != "toml")
}

type Watch = (notify::RecommendedWatcher, Arc<std::sync::atomic::AtomicBool>);

/// Watches the folders of every known file. Folders, because programs save
/// by replacing the file, which would end a watch on the file itself.
fn watch(snap: &Snapshot, paths: &Paths, tx: &Sender<Request>) -> Option<Watch> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let files: HashMap<PathBuf, ()> = snap
        .apps
        .iter()
        .flat_map(|a| &a.merged.source)
        .filter(|s| s.format.is_file())
        .filter_map(|s| Some(expand(s.path.as_deref()?)))
        .chain(paths.watch.iter().cloned())
        // Behind a link, the folder where it changes is another one.
        .flat_map(|p| [real_target(&p), p])
        .map(|p| (p, ()))
        .collect();
    // What shapes the catalog itself: descriptors, overlays and nav.toml.
    let mut catalog: Vec<PathBuf> = paths.descriptor_dirs.clone();
    catalog.extend([paths.config_dir.join("overlays"), paths.config_dir.join("nav.toml")]);
    let dirs: BTreeSet<PathBuf> = files
        .keys()
        .chain(&catalog)
        .filter_map(|f| {
            if f.is_dir() {
                Some(f.clone())
            } else {
                f.parent().map(Into::into)
            }
        })
        .collect();
    let queued = Arc::new(AtomicBool::new(false));
    let (flag, tx) = (queued.clone(), Mutex::new(tx.clone()));
    let mut w = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        let Ok(e) = e else { return };
        if matches!(e.kind, notify::EventKind::Access(_)) {
            return;
        }
        let within = |p: &PathBuf, set: &dyn Fn(&std::path::Path) -> bool| set(p) || p.parent().is_some_and(set);
        if e.paths
            .iter()
            .any(|p| within(p, &|x| catalog.iter().any(|c| c == x)) && !is_temporary(p))
        {
            let _ = tx.lock().unwrap().send(Request::Rescan);
            return;
        }
        let ours = e.paths.iter().any(|p| within(p, &|x| files.contains_key(x)));
        if ours && !flag.swap(true, Ordering::AcqRel) {
            let _ = tx.lock().unwrap().send(Request::FilesChanged);
        }
    })
    .ok()?;
    for d in dirs {
        let _ = w.watch(&d, RecursiveMode::NonRecursive);
    }
    Some((w, queued))
}

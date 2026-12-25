//! Builds the catalog (providers + files + layers) and performs writes:
//! validate, snapshot, edit, verify, save, record, apply.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::{command, dbus, gsettings, json, kconfig, lines, toml as tomlb, yaml};
use crate::descriptor::{Category, Descriptor, EnumOption, Format, Kind, Setting, Source};
use crate::error::{Error, Result};
use crate::fsutil::{self, expand};
use crate::guard::{self, Context, Known, Lock, Version};
use crate::history::{Entry, History};
use crate::nav::{self, Nav, Ref};
use crate::overlay::{self, Overlay};
use crate::reader::{self, Reader, Reading};
use crate::{data, lang, options, provider, tr, value};

#[derive(Debug, Clone)]
pub struct Paths {
    /// Extra descriptor folders, most important first.
    pub descriptor_dirs: Vec<PathBuf>,
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    /// The last catalog is kept here so the window opens full at once.
    pub cache_dir: PathBuf,
    /// Files or folders the UI also wants to hear about.
    pub watch: Vec<PathBuf>,
    /// Run the system providers. Off in tests.
    pub providers: bool,
    /// The disk to describe: "/", or a copy of another system in tests.
    pub root: PathBuf,
    /// Command that reverts a risky change if this program dies before the
    /// answer (see `Engine::recover`).
    pub guardian: Vec<String>,
}

impl Paths {
    /// Standard locations; DIAL_CONFIG_DIR and DIAL_STATE_DIR override them.
    pub fn from_env() -> Self {
        let dir = |var: &str, default: &str| std::env::var(var).map_or_else(|_| expand(default), PathBuf::from);
        let config_dir = dir("DIAL_CONFIG_DIR", "$XDG_CONFIG_HOME/dial");
        Paths {
            descriptor_dirs: vec![
                config_dir.join("descriptors"),
                expand("$XDG_DATA_HOME/dial/descriptors"),
                "/usr/share/dial/descriptors".into(),
            ],
            cache_dir: dir("DIAL_CACHE_DIR", "$XDG_CACHE_HOME/dial"),
            state_dir: dir("DIAL_STATE_DIR", "$XDG_STATE_HOME/dial"),
            config_dir,
            watch: Vec::new(),
            providers: true,
            root: "/".into(),
            guardian: Vec::new(),
        }
    }

    fn overlay(&self, app: &str) -> PathBuf {
        self.config_dir.join("overlays").join(format!("{app}.toml"))
    }
}

#[derive(Debug, Clone)]
pub struct App {
    /// As generated or written on disk.
    pub base: Descriptor,
    /// With curation and the user's edits applied. This is what the UI shows.
    pub merged: Descriptor,
    pub hidden: HashSet<String>,
    pub app_hidden: bool,
    /// Shipped titles, descriptions and placement for generated descriptors.
    curated: Option<Arc<Overlay>>,
    pub overlay: Overlay,
    /// Requirements that are not met; empty means the app is available.
    pub missing: Vec<String>,
    context: Arc<Context>,
}

impl App {
    fn new(
        base: Descriptor,
        curated: Option<Arc<Overlay>>,
        overlay: Overlay,
        missing: Vec<String>,
        context: Arc<Context>,
    ) -> Self {
        let mut a = App {
            merged: Descriptor::default(),
            hidden: HashSet::new(),
            app_hidden: false,
            base,
            curated,
            overlay,
            missing,
            context,
        };
        a.rebuild();
        a
    }

    fn rebuild(&mut self) {
        let known = &self.context.known;
        let mut m = overlay::merge(&self.base, self.curated.as_deref(), Some(&self.overlay), known);
        if self.overlay.app.editable == Some(true) {
            let open = m
                .descriptor
                .setting
                .iter_mut()
                .filter(|s| s.lock == Some(Lock::Undescribed));
            open.for_each(|s| s.lock = None);
        }
        let base: HashMap<&str, &Setting> = self.base.setting.iter().map(|s| (s.id.as_str(), s)).collect();
        let d = &m.descriptor;
        let locks: Vec<Option<Lock>> = d
            .setting
            .iter()
            .map(|s| {
                self.context
                    .lock(d, d.source_for(s), base.get(s.id.as_str()).copied(), s)
            })
            .collect();
        for (s, l) in m.descriptor.setting.iter_mut().zip(locks) {
            s.lock = l;
        }
        (self.merged, self.hidden, self.app_hidden) = (m.descriptor, m.hidden, m.app_hidden);
    }

    pub fn id(&self) -> &str {
        &self.base.app.id
    }

    pub fn available(&self) -> bool {
        self.missing.is_empty()
    }

    /// As shipped: without the user's edits.
    pub fn shipped(&self) -> overlay::Merged {
        overlay::merge(&self.base, self.curated.as_deref(), None, &self.context.known)
    }

    pub fn shown(&self) -> bool {
        self.available() && !self.app_hidden
    }

    pub fn visible(&self) -> impl Iterator<Item = &Setting> {
        self.merged.setting.iter().filter(|s| !self.hidden.contains(&s.id))
    }
}

/// Immutable view of the catalog, shared with the UI and the read threads.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub apps: Vec<App>,
    pub nav: Nav,
    index: HashMap<String, usize>,
    /// Descriptors or overlays that failed to parse or have problems.
    pub problems: Vec<String>,
    /// The installed Plasma, if any.
    pub plasma: Option<Version>,
}

impl Snapshot {
    /// Whether the window would look the same with the other one.
    pub fn same(&self, o: &Snapshot) -> bool {
        self.problems == o.problems
            && self.nav == o.nav
            && self.apps.len() == o.apps.len()
            && self
                .apps
                .iter()
                .zip(&o.apps)
                .all(|(a, b)| a.merged == b.merged && a.missing == b.missing)
    }

    pub fn app(&self, id: &str) -> Result<&App> {
        self.index
            .get(id)
            .map(|i| &self.apps[*i])
            .ok_or_else(|| Error::UnknownApp(id.into()))
    }

    pub fn setting(&self, r: &Ref) -> Result<(&App, &Setting)> {
        let app = self.app(&r.app)?;
        let s = app
            .merged
            .setting(&r.setting)
            .ok_or_else(|| Error::UnknownSetting(format!("{}/{}", r.app, r.setting)))?;
        Ok((app, s))
    }

    /// Settings the user (or the shipped curation) hid from a page, for the
    /// edit mode.
    pub fn hidden_on(&self, topic: &str, page: &str) -> Vec<Ref> {
        let apps = self.apps.iter().filter(|a| a.shown() && !a.hidden.is_empty());
        apps.flat_map(|a| {
            let hidden = a.merged.setting.iter().filter(|s| a.hidden.contains(&s.id));
            hidden
                .filter(|s| {
                    let p = nav::place(&a.merged.app, s);
                    p.topic == topic && p.page == page
                })
                .map(|s| Ref::new(a.id(), &s.id))
        })
        .collect()
    }

    /// Current values. Files are parsed once and commands run in parallel.
    pub fn read(&self, refs: &[Ref]) -> Vec<Result<Reading>> {
        let mut reader = Reader::default();
        let found: Vec<_> = refs.iter().map(|r| self.setting(r)).collect();
        let mut by_app: HashMap<&str, (&App, Vec<&Setting>)> = HashMap::new();
        for (a, s) in found.iter().flatten() {
            by_app.entry(a.id()).or_insert((a, Vec::new())).1.push(s);
        }
        for (a, ss) in by_app.into_values() {
            reader.prefetch(&a.merged, ss);
        }
        found
            .into_iter()
            .map(|f| f.and_then(|(a, s)| read_with(&mut reader, a, s)))
            .collect()
    }

    /// Case- and accent-insensitive search; every word must match. Best
    /// matches first: title, then description and keywords, then place.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Ref> {
        let q = fold(query);
        let words: Vec<&str> = q.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(u32, &App, &Setting)> = Vec::new();
        for app in self.apps.iter().filter(|a| a.shown()) {
            let name = fold(&app.merged.app.name);
            for s in app.visible() {
                let title = fold(&s.title);
                let about = fold(&format!(
                    "{} {} {}",
                    s.description.as_deref().unwrap_or(""),
                    s.keywords.join(" "),
                    s.id
                ));
                let place = fold(&format!(
                    "{} {}",
                    s.page.as_deref().unwrap_or(""),
                    s.section.as_deref().unwrap_or("")
                ));
                let score = words.iter().try_fold(0u32, |sum, w| {
                    Some(
                        sum + match () {
                            _ if title.starts_with(w) => 0,
                            _ if title.contains(&format!(" {w}")) => 1,
                            _ if title.contains(w) => 3,
                            _ if about.contains(w) => 6,
                            _ if place.contains(w) => 8,
                            _ if name.contains(w) => 9,
                            _ => return None,
                        },
                    )
                });
                if let Some(score) = score {
                    let rank = match app.merged.app.category {
                        Category::Discovered => 40,
                        _ if s.advanced => 10,
                        _ => 0,
                    };
                    hits.push((score * 2 + rank, app, s));
                }
            }
        }
        // Equal matches follow the order of the topics on screen.
        hits.sort_by_cached_key(|(score, a, s)| {
            let topic = nav::place(&a.merged.app, s).topic;
            (*score, self.nav.topics.iter().position(|t| t.id == topic))
        });
        hits.into_iter()
            .take(limit)
            .map(|(_, a, s)| Ref::new(a.id(), &s.id))
            .collect()
    }
}

/// Lowercase without Spanish/Latin accents.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

fn read_with(reader: &mut Reader, app: &App, s: &Setting) -> Result<Reading> {
    if s.kind == Kind::Action {
        return Ok(Reading::default());
    }
    let src = app.merged.source_for(s).ok_or_else(|| Error::NoSource(s.id.clone()))?;
    reader.read(s, src)
}

/// The options of an enum, including the ones found on this machine.
pub fn options_of(s: &Setting) -> Vec<EnumOption> {
    let mut v = s.options.clone();
    if let Some(from) = &s.options_from {
        v.extend(options::cached(from).iter().filter(|o| !s.options.contains(o)).cloned());
    }
    v
}

#[derive(Debug, Default)]
pub struct WriteReport {
    /// Journal id of the change; None when nothing had to change.
    pub entry: Option<u128>,
    /// Apply hooks that failed. The value itself was saved.
    pub warnings: Vec<String>,
    /// The change must be confirmed or undone (see `Setting::confirm`).
    pub confirm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Write,
    /// One more setting of a change that already has its entry.
    Part,
    /// Goes back to the value before that entry.
    Undo(u128),
    /// The same for an unconfirmed change: no check may stop it.
    Revert(u128),
}

impl Mode {
    fn undo_of(self) -> Option<u128> {
        match self {
            Mode::Write | Mode::Part => None,
            Mode::Undo(id) | Mode::Revert(id) => Some(id),
        }
    }
}

/// A shipped patch that writes with a program, as something to look for.
fn as_tool(p: &overlay::SettingPatch) -> Option<Setting> {
    Some(Setting {
        write: Some(p.write.clone()?),
        ..Default::default()
    })
}

const CACHE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Cache {
    version: String,
    lang: String,
    /// What was installed when it was saved.
    mark: u64,
    plasma: Option<Version>,
    unproven: HashSet<String>,
    bases: Vec<Descriptor>,
    missing: Vec<Vec<String>>,
}

pub struct Engine {
    snapshot: Arc<Snapshot>,
    pub history: History,
    pub paths: Paths,
    /// What the next change must bring back with it when undone.
    together: Vec<(Ref, Option<Value>)>,
}

impl Engine {
    pub fn load(paths: Paths) -> Self {
        let mut e = Engine::new(paths);
        e.rescan(false);
        e
    }

    fn new(paths: Paths) -> Self {
        Engine {
            snapshot: Arc::default(),
            history: History::new(&paths.state_dir),
            together: Vec::new(),
            paths,
        }
    }

    /// The catalog of the last run, if there is one. Much faster than a
    /// scan, but it may be stale: follow it with `rescan`.
    pub fn load_cached(paths: Paths) -> Self {
        let mut e = Engine::new(paths);
        match read_cache(&e.paths) {
            Some(c) => e.adopt(Scan {
                bases: c.bases,
                missing: c.missing,
                problems: Vec::new(),
                plasma: c.plasma,
                unproven: c.unproven,
            }),
            None => e.rescan(false),
        }
        e
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.clone()
    }

    /// Rebuilds the whole catalog. `discover` also scans ~/.config for
    /// programs nobody described.
    pub fn rescan(&mut self, discover: bool) {
        self.adopt(scan(&self.paths, discover));
    }

    /// Publishes a finished scan, with the shipped and the user's layers on
    /// top of it.
    pub fn adopt(&mut self, scan: Scan) {
        let mut problems = scan.problems;
        let curated = load_curated(&mut problems);
        // Without providers there is no KDE to compare with.
        let known = if self.paths.providers {
            Known::shipped()
        } else {
            Known::default()
        };
        let mut context = Context::new(scan.plasma, known, scan.unproven);
        let extra = curated.values().flat_map(|o| &o.setting);
        let kconfig = scan
            .bases
            .iter()
            .flat_map(|b| &b.source)
            .any(|s| s.format == Format::Kconfig);
        let tools: Vec<Setting> = curated
            .values()
            .flat_map(|o| o.settings.values())
            .filter_map(as_tool)
            .collect();
        context.look_for_tools(
            scan.bases.iter().flat_map(|b| &b.setting).chain(extra).chain(&tools),
            kconfig,
        );
        let context = Arc::new(context);
        let apps = scan
            .bases
            .into_iter()
            .zip(scan.missing)
            .map(|(b, missing)| {
                let ov = load_overlay(&self.paths.overlay(&b.app.id), &mut problems);
                let cur = curated.get(&b.app.id).cloned();
                App::new(b, cur, ov, missing, context.clone())
            })
            .collect();
        self.publish(apps, problems, scan.plasma);
    }

    fn publish(&mut self, apps: Vec<App>, mut problems: Vec<String>, plasma: Option<Version>) {
        let user_nav = fs::read_to_string(self.paths.config_dir.join("nav.toml")).ok();
        let nav = Nav::build(&apps, user_nav.as_deref(), &mut problems);
        let index = apps.iter().enumerate().map(|(i, a)| (a.id().to_string(), i)).collect();
        self.snapshot = Arc::new(Snapshot {
            apps,
            nav,
            index,
            problems,
            plasma,
        });
    }

    pub fn read(&self, r: &Ref) -> Result<Reading> {
        self.snapshot
            .read(std::slice::from_ref(r))
            .pop()
            .expect("one ref in, one result out")
    }

    /// Writes a value. `None` resets the setting: the key is removed so the
    /// program's own default applies again.
    pub fn write(&mut self, r: &Ref, value: Option<Value>) -> Result<WriteReport> {
        self.write_inner(r, value, Mode::Write)
    }

    /// Writes several settings as one change: undoing it brings back all of
    /// them. If one fails, the ones already written go back.
    pub fn write_all(&mut self, list: Vec<(Ref, Option<Value>)>) -> Result<WriteReport> {
        let refs: Vec<Ref> = list.iter().map(|(r, _)| r.clone()).collect();
        let before = self.snapshot.read(&refs);
        let mut bundle = Vec::new();
        let mut changes = Vec::new();
        for ((r, v), now) in list.into_iter().zip(before) {
            let old = now?.stored;
            if old != v {
                bundle.push((r.clone(), old));
                changes.push((r, v));
            }
        }
        self.together = bundle.clone();
        let mut first = WriteReport::default();
        for (i, (r, v)) in changes.into_iter().enumerate() {
            let done = match first.entry.is_none() {
                true => self.write_inner(&r, v, Mode::Write),
                false => self.write_inner(&r, v, Mode::Part),
            };
            match done {
                Ok(rep) if first.entry.is_none() => first = rep,
                Ok(rep) => first.warnings.extend(rep.warnings),
                Err(e) => {
                    self.together.clear();
                    for (r, old) in bundle.into_iter().take(i).rev() {
                        let _ = self.write_inner(&r, old, Mode::Undo(first.entry.unwrap_or_default()));
                    }
                    if first.confirm {
                        self.settle();
                    }
                    return Err(e);
                }
            }
        }
        self.together.clear();
        Ok(first)
    }

    fn write_inner(&mut self, r: &Ref, value: Option<Value>, mode: Mode) -> Result<WriteReport> {
        let snap = self.snapshot();
        let (app, s) = snap.setting(r)?;
        if s.kind == Kind::Action {
            let argv = command::prepare(s.write.as_deref().unwrap_or_default(), None);
            command::launch(&argv).map_err(|msg| Error::Command {
                cmd: argv.join(" "),
                msg,
            })?;
            return Ok(WriteReport::default());
        }
        let base = app.base.setting(&s.id);
        // Going back from a change made seconds ago is always allowed.
        if !matches!(mode, Mode::Revert(_)) {
            if let Some(l) = &s.lock {
                return Err(Error::Locked(l.clone()));
            }
            base.map_or(Ok(()), guard::recheck).map_err(Error::Locked)?;
        }
        let src = app.merged.source_for(s).ok_or_else(|| Error::NoSource(s.id.clone()))?;
        let reading = read_with(&mut Reader::default(), app, s)?;
        if reading.locked {
            return Err(Error::Immutable(s.title.clone()));
        }
        let mut new = match value {
            // What was there before goes back as it was, even if it was odd.
            Some(v) if mode.undo_of().is_some() => Some(v),
            Some(v) => Some(value::validate(s, &options_of(s), v).map_err(Error::Invalid)?),
            None => None,
        };
        let resetting = new.is_none();
        // Commands and D-Bus properties have no key to remove: resetting
        // means writing the default.
        let by_command = s.write.is_some() || src.format == Format::Command;
        if new.is_none() && (by_command || src.format == Format::Dbus) {
            if s.unset.is_none() {
                new = reading.fallback.clone();
            }
            // With no default known, only what has a way to go can be removed.
            if new.is_none() && s.unset.is_none() && src.format != Format::Kconfig {
                return Err(Error::Invalid(tr!("no se conoce su valor de fábrica")));
            }
        }
        let unchanged = match (&reading.stored, &new) {
            (Some(a), Some(b)) => value::same(a, b),
            (None, None) => true,
            _ => false,
        };
        if unchanged && mode.undo_of().is_none() {
            return Ok(WriteReport::default());
        }
        if mode.undo_of().is_none()
            && src.format == Format::Kconfig
            && let (Some(b), Some(v)) = (base, &new)
            && !guard::fits(b, &value::plain(&value::encode(s, src.format, v)))
        {
            return Err(Error::Invalid(tr!("KDE no admite «{}» aquí", value::plain(v))));
        }

        let id = History::next_id();
        let file = src
            .format
            .is_file()
            .then(|| expand(src.path.as_deref().unwrap_or_default()));
        let snapshot = match &file {
            // Going back can't depend on there being room for a copy.
            Some(f) if mode.undo_of().is_some() => self.history.snapshot(id, f).ok().flatten(),
            Some(f) => self.history.snapshot(id, f)?,
            None => None,
        };
        // A theme changes many settings at once; undoing it needs them all.
        let mut bundle: Vec<(Ref, Option<Value>)> = match mode {
            Mode::Write | Mode::Part => {
                let refs: Vec<Ref> = s.bundle.iter().filter_map(|b| Ref::parse(b)).collect();
                let now = snap.read(&refs);
                refs.into_iter()
                    .zip(now)
                    .filter_map(|(r, v)| Some((r, v.ok()?.stored)))
                    .collect()
            }
            _ => Vec::new(),
        };
        if mode == Mode::Write {
            bundle.append(&mut self.together);
        }
        // What applies now, for hooks that need it.
        let now = value::plain(new.as_ref().or(reading.fallback.as_ref()).unwrap_or(&Value::Null));
        let before = reading.effective().cloned();
        let entry = Entry {
            id,
            app: r.app.clone(),
            setting: r.setting.clone(),
            old: reading.stored,
            new: new.clone(),
            file: file.clone(),
            snapshot,
            undo_of: mode.undo_of(),
            bundle,
            part: mode == Mode::Part,
        };
        let confirm = s.confirm && mode == Mode::Write;
        // On disk before touching anything: this change may take the whole
        // session down with it.
        let note = if confirm { Some(self.arm(&entry)?) } else { None };
        let mut warnings = Vec::new();
        let same = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
            (Some(a), Some(b)) => value::same(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let stored = store(s, src, file.as_deref(), new.as_ref(), by_command).or_else(|e| {
            let now = read_with(&mut Reader::default(), app, s).ok();
            let is = |v: Option<&Value>| now.as_ref().is_some_and(|n| same(n.effective(), v));
            // Some KDE tools fail when the value is already the one in use.
            if by_command && new.is_some() && is(new.as_ref()) {
                if !is(before.as_ref()) {
                    // Saved, but something else went wrong: a service that
                    // is on from now on and didn't start.
                    warnings.push(e.to_string());
                }
                return Ok(());
            }
            // Its default may be a name the tool doesn't take ("default").
            let remove = by_command && resetting && src.format == Format::Kconfig;
            if remove {
                return store(s, src, file.as_deref(), None, false);
            }
            // It failed after changing something, or nobody knows: with an
            // entry it can still go back, by itself if it was a risky one.
            let moved = now.is_some() && !is(before.as_ref());
            if (by_command || src.format == Format::Dbus) && (moved || (confirm && now.is_none())) {
                warnings.push(e.to_string());
                return Ok(());
            }
            Err(e)
        });
        if let Err(e) = stored {
            if confirm {
                self.settle();
            }
            return Err(e);
        }
        // Files are proven when written. A tool may say yes and do nothing.
        if (by_command || src.format == Format::Dbus) && new.is_some() && !same(before.as_ref(), new.as_ref()) {
            let start = std::time::Instant::now();
            while let Ok(now) = read_with(&mut Reader::default(), app, s)
                && same(now.effective(), before.as_ref())
            {
                if start.elapsed().as_millis() > 1000 {
                    let old = before.as_ref().map(value::plain).unwrap_or_default();
                    warnings.push(tr!("sigue en «{}»", old));
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        if let Err(e) = self.history.record(entry.clone()) {
            // Nothing stays changed without a way back.
            if mode.undo_of().is_none() && self.put_back(&entry, Mode::Revert(id)).is_ok() {
                if confirm {
                    self.settle();
                }
                return Err(e);
            }
            warnings.push(e.to_string());
        }
        for argv in src.apply.iter().chain(&s.apply) {
            let argv = command::prepare(argv, Some(&now));
            if let Err(e) = command::run(&argv, command::READ_TIMEOUT * 2) {
                warnings.push(format!("{}: {e}", argv[0]));
            }
        }
        if let Some(f) = note {
            // The time to answer starts now: there may have been a password.
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        Ok(WriteReport {
            entry: Some(id),
            warnings,
            confirm,
        })
    }

    fn pending(&self) -> PathBuf {
        pending(&self.paths)
    }

    /// Leaves a note, and someone outside this process who reads it. It is
    /// locked while the change is being made; if we die, the lock goes too.
    fn arm(&self, e: &Entry) -> Result<fs::File> {
        let path = self.pending();
        fsutil::private_dir(&self.paths.state_dir).map_err(|x| Error::io(&path, x))?;
        let text = serde_json::to_vec(e).expect("entry serializes");
        fsutil::atomic_write(&path, &text).map_err(|x| Error::io(&path, x))?;
        let note = fs::File::options().write(true).open(&path);
        let note = note
            .and_then(|f| f.lock().map(|()| f))
            .map_err(|x| Error::io(&path, x))?;
        if !self.paths.guardian.is_empty() {
            // Without it the change still goes back while Dial is alive.
            let _ = command::launch_apart(&self.paths.guardian);
        }
        Ok(note)
    }

    /// The user answered, or the change was reverted: nothing is pending.
    pub fn settle(&self) {
        let _ = fs::remove_file(self.pending());
    }

    /// Reverts a risky change that nobody confirmed because the program that
    /// made it is gone. If it can't, the note stays for the next try.
    pub fn recover(&mut self) -> Option<(Ref, Result<WriteReport>)> {
        let _mine = overdue(&self.paths)?;
        let e: Entry = serde_json::from_slice(&fs::read(self.pending()).ok()?).ok()?;
        let done = self.put_back(&e, Mode::Revert(e.id));
        if done.is_ok() {
            self.settle();
        }
        Some((Ref::new(&e.app, &e.setting), done))
    }

    /// Reverts the most recent change that was not undone yet.
    pub fn undo(&mut self) -> Result<(Entry, WriteReport)> {
        self.history.sync();
        let id = self.history.last_undoable().ok_or(Error::NothingToUndo)?.id;
        self.undo_entry(id)
    }

    /// Reverts one specific change.
    pub fn undo_entry(&mut self, id: u128) -> Result<(Entry, WriteReport)> {
        self.go_back(id, Mode::Undo(id))
    }

    /// Like `undo_entry`, for a change that was never confirmed.
    pub fn revert(&mut self, id: u128) -> Result<(Entry, WriteReport)> {
        let done = self.go_back(id, Mode::Revert(id));
        if done.is_ok() {
            self.settle();
        }
        done
    }

    fn go_back(&mut self, id: u128, mode: Mode) -> Result<(Entry, WriteReport)> {
        let e = self.history.entry(id).cloned().ok_or(Error::NothingToUndo)?;
        let report = self.put_back(&e, mode)?;
        Ok((e, report))
    }

    /// Everything that `e` changed, as it was.
    fn put_back(&mut self, e: &Entry, mode: Mode) -> Result<WriteReport> {
        let mut report = match self.write_inner(&Ref::new(&e.app, &e.setting), e.old.clone(), mode) {
            Ok(r) => r,
            // The settings it overwrote say what there was before.
            Err(_) if !e.bundle.is_empty() => WriteReport::default(),
            Err(x) => return Err(x),
        };
        for (at, old) in &e.bundle {
            let same = self.read(at).is_ok_and(|now| now.stored == *old);
            if !same && let Err(x) = self.write_inner(at, old.clone(), mode) {
                report.warnings.push(format!("{}: {x}", at.setting));
            }
        }
        Ok(report)
    }

    /// Replaces the user's edits for one app and rebuilds it.
    pub fn save_overlay(&mut self, app_id: &str, ov: Overlay) -> Result<()> {
        let path = self.paths.overlay(app_id);
        self.snapshot.app(app_id)?;
        if ov.is_empty() {
            if path.exists() {
                fs::remove_file(&path).map_err(|e| Error::io(&path, e))?;
            }
        } else {
            fsutil::atomic_write(&path, ov.to_toml().as_bytes()).map_err(|e| Error::io(&path, e))?;
        }
        let mut apps = self.snapshot.apps.clone();
        if let Some(a) = apps.iter_mut().find(|a| a.id() == app_id) {
            a.overlay = ov;
            a.rebuild();
        }
        self.publish(apps, self.snapshot.problems.clone(), self.snapshot.plasma);
        Ok(())
    }
}

pub fn pending(paths: &Paths) -> PathBuf {
    paths.state_dir.join("pending.json")
}

/// The note of a risky change that nobody answered in time, locked so only
/// one program sees to it. None while the change is still being made, and
/// some seconds more than the window takes to revert it by itself.
pub fn overdue(paths: &Paths) -> Option<fs::File> {
    let f = fs::File::open(pending(paths)).ok()?;
    let age = f.metadata().ok()?.modified().ok()?.elapsed().unwrap_or_default();
    let late = age.as_secs() >= crate::service::CONFIRM_SECONDS + 3;
    (late && f.try_lock().is_ok()).then_some(f)
}

/// Two providers can describe the same key of the same file. Keep the first
/// (providers run in order of how well they know the setting).
fn dedupe(bases: &mut [Descriptor]) {
    let mut seen = HashSet::new();
    for d in bases {
        let addr: Vec<_> = d
            .setting
            .iter()
            .map(|s| {
                let src = d.source_for(s)?;
                (src.format != Format::Command && s.kind != Kind::Action).then(|| {
                    let path = expand(src.path.as_deref().unwrap_or_default());
                    (src.format, path, s.group_parts(), s.key.clone())
                })
            })
            .collect();
        let mut it = addr.into_iter();
        d.setting.retain(|_| it.next().flatten().is_none_or(|a| seen.insert(a)));
    }
}

/// What was found on this machine, before adding titles and the user's edits.
#[derive(Debug, Default)]
pub struct Scan {
    bases: Vec<Descriptor>,
    missing: Vec<Vec<String>>,
    problems: Vec<String>,
    plasma: Option<Version>,
    unproven: HashSet<String>,
}

/// Needs no engine, so it can run on another thread.
pub fn scan(paths: &Paths, discover: bool) -> Scan {
    options::clear_cache();
    let mut problems = Vec::new();
    let mut bases: Vec<Descriptor> = Vec::new();
    let user = paths.descriptor_dirs.iter().flat_map(|d| data::read_folder(d));
    let shipped = if paths.providers {
        data::folder("descriptors")
    } else {
        Vec::new()
    };
    for (file, text) in user.chain(shipped) {
        match Descriptor::from_toml(&text) {
            Ok(mut d) => {
                if !Path::new(&file).is_absolute() {
                    d.translate();
                }
                problems.extend(d.problems().into_iter().map(|p| format!("{file}: {p}")));
                bases.push(d);
            }
            Err(e) => problems.push(format!("{file}: {e}")),
        }
    }
    if paths.providers {
        bases.extend(provider::run_all(&paths.root));
    }
    let plasma = paths.providers.then(|| guard::plasma_version(&paths.root)).flatten();
    let curated = load_curated(&mut Vec::new());
    if let Some(v) = plasma {
        let known = Known::shipped();
        // An older version is simply missing what came later.
        if v > known.newest {
            let titled = |app: &str, id: &str| {
                let p = curated.get(app).and_then(|o| o.settings.get(id));
                p.is_some_and(|p| p.title.is_some() && p.hidden != Some(true))
            };
            provider::kcfg::ghosts(&mut bases, &known, titled);
        }
    }
    if discover {
        let known = bases
            .iter()
            .flat_map(|d| &d.source)
            .filter(|s| s.format.is_file())
            .filter_map(|s| s.path.as_deref().map(expand))
            .collect();
        bases.extend(provider::discover::generate(&known));
    }
    // The first descriptor with an id wins: the user's files come first.
    let mut ids = HashSet::new();
    bases.retain(|d| ids.insert(d.app.id.clone()));
    dedupe(&mut bases);

    let missing = check_requirements(&bases);
    let extra = curated.values().flat_map(|o| &o.setting);
    let unproven = guard::unproven(&paths.root, bases.iter().flat_map(|b| &b.setting).chain(extra));
    let scan = Scan {
        bases,
        missing,
        problems,
        plasma,
        unproven,
    };
    if discover && paths.providers {
        write_cache(paths, &scan);
    }
    scan
}

fn cache_file(paths: &Paths) -> PathBuf {
    paths.cache_dir.join("catalog.json")
}

fn read_cache(paths: &Paths) -> Option<Cache> {
    let c: Cache = serde_json::from_slice(&fs::read(cache_file(paths)).ok()?).ok()?;
    let fresh = c.version == CACHE_VERSION && c.lang == lang::current() && c.mark == guard::fingerprint(&paths.root);
    (paths.providers && fresh && c.bases.len() == c.missing.len()).then_some(c)
}

fn write_cache(paths: &Paths, scan: &Scan) {
    #[derive(Serialize)]
    struct Out<'a> {
        version: &'a str,
        lang: String,
        mark: u64,
        plasma: Option<Version>,
        unproven: &'a HashSet<String>,
        bases: &'a [Descriptor],
        missing: &'a [Vec<String>],
    }
    let out = Out {
        version: CACHE_VERSION,
        lang: lang::current(),
        mark: guard::fingerprint(&paths.root),
        plasma: scan.plasma,
        unproven: &scan.unproven,
        bases: &scan.bases,
        missing: &scan.missing,
    };
    // Only a shortcut: failing to save it changes nothing.
    if fsutil::private_dir(&paths.cache_dir).is_ok()
        && let Ok(text) = serde_json::to_vec(&out)
    {
        let _ = fsutil::atomic_write(&cache_file(paths), &text);
    }
}

/// `data/curated/*.toml`: each file maps app ids to overlays.
fn load_curated(problems: &mut Vec<String>) -> HashMap<String, Arc<Overlay>> {
    let mut out: HashMap<String, Overlay> = HashMap::new();
    for (file, text) in data::folder("curated") {
        match toml::from_str::<HashMap<String, Overlay>>(&text) {
            Ok(m) => {
                for (app, mut ov) in m {
                    ov.translate();
                    if out.insert(app.clone(), ov).is_some() {
                        problems.push(format!("{file}: '{app}' is curated twice"));
                    }
                }
            }
            Err(e) => problems.push(format!("{file}: {e}")),
        }
    }
    out.into_iter().map(|(k, v)| (k, Arc::new(v))).collect()
}

fn load_overlay(path: &Path, problems: &mut Vec<String>) -> Overlay {
    let Ok(text) = fs::read_to_string(path) else {
        return Overlay::default();
    };
    let read = Overlay::from_toml(&text).map(|mut o| {
        // Places are saved in the source language, to survive a change of it.
        for p in o.settings.values_mut() {
            for f in [&mut p.page, &mut p.section].into_iter().flatten() {
                *f = lang::t(f);
            }
        }
        o
    });
    read.unwrap_or_else(|e| {
        problems.push(format!("{}: {e}", path.display()));
        Overlay::default()
    })
}

fn check_requirements(bases: &[Descriptor]) -> Vec<Vec<String>> {
    std::thread::scope(|sc| {
        let hs: Vec<_> = bases
            .iter()
            .map(|d| {
                let r = &d.app.requires;
                let mut out: Vec<String> = r
                    .files
                    .iter()
                    .filter(|f| !expand(f).exists())
                    .map(|f| format!("file {f}"))
                    .collect();
                out.extend(
                    r.commands
                        .iter()
                        .filter(|c| fsutil::which(c).is_none())
                        .map(|c| format!("command {c}")),
                );
                // Probes spawn programs, so they run side by side.
                let probes = (out.is_empty() && !r.probe.is_empty()).then(|| {
                    sc.spawn(move || {
                        let failed =
                            |p: &&Vec<String>| command::run(&command::prepare(p, None), command::READ_TIMEOUT).is_err();
                        r.probe
                            .iter()
                            .filter(failed)
                            .map(|p| format!("check failed: {}", p.join(" ")))
                            .collect::<Vec<_>>()
                    })
                });
                (out, probes)
            })
            .collect();
        hs.into_iter()
            .map(|(mut out, h)| {
                out.extend(h.into_iter().flat_map(|h| h.join().unwrap_or_default()));
                out
            })
            .collect()
    })
}

/// Saves `new` (None removes the key) wherever the setting lives.
fn store(s: &Setting, src: &Source, file: Option<&Path>, new: Option<&Value>, by_command: bool) -> Result<()> {
    let key = s.key.as_deref().unwrap_or_default();
    let group = s.group_parts();
    let failed = |cmd: &str| {
        let cmd = cmd.to_string();
        move |msg| Error::Command { cmd, msg }
    };
    if by_command && (new.is_some() || s.unset.is_some()) {
        let template = if new.is_some() { &s.write } else { &s.unset };
        let template = template
            .as_deref()
            .ok_or_else(|| Error::Invalid(tr!("«{}» es de solo lectura", s.title)))?;
        let text = new
            .map(|v| value::plain(&value::encode(s, Format::Command, v)))
            .unwrap_or_default();
        let argv = command::prepare(template, Some(&text));
        return command::run(&argv, command::WRITE_TIMEOUT)
            .map(drop)
            .map_err(failed(&argv[0]));
    }
    let raw = new.map(|v| value::encode(s, src.format, v));
    let text = raw.as_ref().map(value::plain);
    match src.format {
        Format::Dbus => {
            let (target, path) = (
                src.interface.as_deref().unwrap_or_default(),
                src.path.as_deref().unwrap_or_default(),
            );
            dbus::write(target, path, key, raw.as_ref().unwrap_or(&Value::Null)).map_err(failed("D-Bus"))
        }
        Format::Gsettings => gsettings::write(&group.concat(), key, raw.as_ref()).map_err(failed("gsettings")),
        Format::Kconfig => {
            kconfig::write(file.expect("file source"), &group, key, text.as_deref()).map_err(failed("kwriteconfig6"))
        }
        format => {
            let path = file.expect("file source");
            let before = match fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(Error::io(path, e)),
            };
            let after = edit_verified(s, format, &group.concat(), key, &before, raw, text.as_deref())
                .map_err(|msg| Error::Edit { path: path.into(), msg })?;
            fsutil::atomic_write(path, after.as_bytes()).map_err(|e| Error::io(path, e))
        }
    }
}

/// Edits the text and proves the result: it must parse, and nothing but the
/// target may differ from the original.
fn edit_verified(
    s: &Setting,
    format: Format,
    group: &str,
    key: &str,
    before: &str,
    raw: Option<Value>,
    text: Option<&str>,
) -> std::result::Result<String, String> {
    let unsafe_edit = || tr!("el cambio tocaría otras partes del archivo, así que no se guardó");
    if matches!(format, Format::Ini | Format::Keyvalue) {
        let ini = format == Format::Ini;
        let mut want = lines::parse(before, ini);
        // "Color" on its own line: a switch that is present or absent.
        let flag = ini && s.kind == Kind::Bool && s.on.as_deref() == Some("");
        let after = lines::edit(before, ini, group, key, text, flag);
        let addr = (group.to_string(), key.to_string());
        match text {
            Some("false") if flag => drop(want.remove(&addr)),
            Some(v) => drop(want.insert(addr, v.trim().to_string())),
            None => drop(want.remove(&addr)),
        }
        return if lines::parse(&after, ini) == want {
            Ok(after)
        } else {
            Err(unsafe_edit())
        };
    }
    // TOML and YAML tell 1 from 1.0, and strict programs do too.
    let raw = raw.map(|v| match v.as_f64() {
        Some(f) if s.kind == Kind::Float && format != Format::Json => {
            serde_json::Number::from_f64(f).map_or(v, Value::Number)
        }
        _ => v,
    });
    let mut want = reader::parse_text(format, before)?;
    json::set(&mut want, key, raw.clone()).map_err(|at| tr!("«{}» no es un grupo de ajustes", at))?;
    let after = match format {
        Format::Json => json::edit(before, key, raw.as_ref()),
        Format::Toml => tomlb::edit(before, key, raw.as_ref()),
        _ => yaml::edit(before, key, raw.as_ref()),
    }?;
    if reader::parse_text(format, &after)? == want {
        Ok(after)
    } else {
        Err(unsafe_edit())
    }
}

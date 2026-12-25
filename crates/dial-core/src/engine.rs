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
use crate::history::{Entry, History};
use crate::nav::{self, Nav, Ref};
use crate::overlay::{self, Overlay};
use crate::reader::{self, Reader, Reading};
use crate::{data, options, provider, value};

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
}

impl App {
    fn new(base: Descriptor, curated: Option<Arc<Overlay>>, overlay: Overlay, missing: Vec<String>) -> Self {
        let mut a = App {
            merged: Descriptor::default(),
            hidden: HashSet::new(),
            app_hidden: false,
            base,
            curated,
            overlay,
            missing,
        };
        a.rebuild();
        a
    }

    fn rebuild(&mut self) {
        let m = overlay::merge(&self.base, self.curated.as_deref().into_iter().chain([&self.overlay]));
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
        overlay::merge(&self.base, self.curated.as_deref())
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
fn fold(s: &str) -> String {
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

const CACHE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Cache {
    version: String,
    bases: Vec<Descriptor>,
    missing: Vec<Vec<String>>,
}

pub struct Engine {
    snapshot: Arc<Snapshot>,
    pub history: History,
    pub paths: Paths,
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
            paths,
        }
    }

    /// The catalog of the last run, if there is one. Much faster than a
    /// scan, but it may be stale: follow it with `rescan`.
    pub fn load_cached(paths: Paths) -> Self {
        let mut e = Engine::new(paths);
        match read_cache(&e.paths) {
            Some(c) => e.assemble(c.bases, c.missing, Vec::new()),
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

    /// Publishes a finished scan.
    pub fn adopt(&mut self, s: Scan) {
        self.assemble(s.bases, s.missing, s.problems);
    }

    /// Adds the shipped and the user's layers on top of the raw catalog.
    fn assemble(&mut self, bases: Vec<Descriptor>, missing: Vec<Vec<String>>, mut problems: Vec<String>) {
        let curated = load_curated(&mut problems);
        let apps = bases
            .into_iter()
            .zip(missing)
            .map(|(b, missing)| {
                let ov = load_overlay(&self.paths.overlay(&b.app.id), &mut problems);
                let cur = curated.get(&b.app.id).cloned();
                App::new(b, cur, ov, missing)
            })
            .collect();
        self.publish(apps, problems);
    }

    fn publish(&mut self, apps: Vec<App>, mut problems: Vec<String>) {
        let user_nav = fs::read_to_string(self.paths.config_dir.join("nav.toml")).ok();
        let nav = Nav::build(&apps, user_nav.as_deref(), &mut problems);
        let index = apps.iter().enumerate().map(|(i, a)| (a.id().to_string(), i)).collect();
        self.snapshot = Arc::new(Snapshot {
            apps,
            nav,
            index,
            problems,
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
        self.write_inner(r, value, None)
    }

    fn write_inner(&mut self, r: &Ref, value: Option<Value>, undo_of: Option<u128>) -> Result<WriteReport> {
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
        let src = app.merged.source_for(s).ok_or_else(|| Error::NoSource(s.id.clone()))?;
        let reading = read_with(&mut Reader::default(), app, s)?;
        if reading.locked {
            return Err(Error::Locked(s.title.clone()));
        }
        let mut new = match value {
            Some(v) => Some(value::validate(s, &options_of(s), v).map_err(Error::Invalid)?),
            None => None,
        };
        // Commands and D-Bus properties have no key to remove: resetting
        // means writing the default.
        let by_command = s.write.is_some() || src.format == Format::Command;
        if new.is_none() && (by_command || src.format == Format::Dbus) {
            let d = reading
                .fallback
                .clone()
                .ok_or_else(|| Error::Invalid("no se conoce su valor de fábrica".into()))?;
            new = Some(d);
        }
        let unchanged = match (&reading.stored, &new) {
            (Some(a), Some(b)) => value::same(a, b),
            (None, None) => true,
            _ => false,
        };
        if unchanged && undo_of.is_none() {
            return Ok(WriteReport::default());
        }

        let id = History::next_id();
        let file = src
            .format
            .is_file()
            .then(|| expand(src.path.as_deref().unwrap_or_default()));
        let snapshot = match &file {
            Some(f) => self.history.snapshot(id, f)?,
            None => None,
        };
        store(s, src, file.as_deref(), new.as_ref(), by_command)?;

        // What applies now, for hooks that need it.
        let now = value::plain(new.as_ref().or(reading.fallback.as_ref()).unwrap_or(&Value::Null));
        self.history.record(Entry {
            id,
            app: r.app.clone(),
            setting: r.setting.clone(),
            old: reading.stored,
            new,
            file,
            snapshot,
            undo_of,
        })?;
        let mut warnings = Vec::new();
        for argv in src.apply.iter().chain(&s.apply) {
            let argv = command::prepare(argv, Some(&now));
            if let Err(e) = command::run(&argv, command::READ_TIMEOUT * 2) {
                warnings.push(format!("{}: {e}", argv[0]));
            }
        }
        Ok(WriteReport {
            entry: Some(id),
            warnings,
            confirm: s.confirm && undo_of.is_none(),
        })
    }

    /// Reverts the most recent change that was not undone yet.
    pub fn undo(&mut self) -> Result<(Entry, WriteReport)> {
        self.history.sync();
        let id = self.history.last_undoable().ok_or(Error::NothingToUndo)?.id;
        self.undo_entry(id)
    }

    /// Reverts one specific change.
    pub fn undo_entry(&mut self, id: u128) -> Result<(Entry, WriteReport)> {
        let e = self.history.entry(id).cloned().ok_or(Error::NothingToUndo)?;
        let report = self.write_inner(&Ref::new(&e.app, &e.setting), e.old.clone(), Some(id))?;
        Ok((e, report))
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
        self.publish(apps, self.snapshot.problems.clone());
        Ok(())
    }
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
            Ok(d) => {
                problems.extend(d.problems().into_iter().map(|p| format!("{file}: {p}")));
                bases.push(d);
            }
            Err(e) => problems.push(format!("{file}: {e}")),
        }
    }
    if paths.providers {
        bases.extend(provider::run_all());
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
    if discover && paths.providers {
        write_cache(paths, &bases, &missing);
    }
    Scan {
        bases,
        missing,
        problems,
    }
}

fn cache_file(paths: &Paths) -> PathBuf {
    paths.cache_dir.join("catalog.json")
}

fn read_cache(paths: &Paths) -> Option<Cache> {
    let c: Cache = serde_json::from_slice(&fs::read(cache_file(paths)).ok()?).ok()?;
    (paths.providers && c.version == CACHE_VERSION && c.bases.len() == c.missing.len()).then_some(c)
}

fn write_cache(paths: &Paths, bases: &[Descriptor], missing: &[Vec<String>]) {
    #[derive(Serialize)]
    struct Out<'a> {
        version: &'a str,
        bases: &'a [Descriptor],
        missing: &'a [Vec<String>],
    }
    let out = Out {
        version: CACHE_VERSION,
        bases,
        missing,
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
                for (app, ov) in m {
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
    Overlay::from_toml(&text).unwrap_or_else(|e| {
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
    if by_command {
        let template = s
            .write
            .as_deref()
            .ok_or_else(|| Error::Invalid(format!("«{}» es de solo lectura", s.title)))?;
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
    if src.root {
        let path = file.unwrap_or(Path::new(""));
        let mut argv = vec![
            "pkexec".into(),
            helper()?,
            path.to_string_lossy().into_owned(),
            group.concat(),
            key.into(),
        ];
        argv.extend(text);
        return command::run(&argv, command::WRITE_TIMEOUT)
            .map(drop)
            .map_err(failed("pkexec"));
    }
    match src.format {
        Format::Dbus => {
            let (target, path) = (
                src.interface.as_deref().unwrap_or_default(),
                src.path.as_deref().unwrap_or_default(),
            );
            dbus::write(target, path, key, raw.as_ref().unwrap_or(&Value::Null)).map_err(failed("D-Bus"))
        }
        Format::Gsettings => gsettings::write(&group.concat(), key, raw.as_ref()).map_err(failed("gsettings")),
        Format::Kconfig => kconfig::write(file.expect("file source"), &group, key, text.as_deref(), true)
            .map_err(failed("kwriteconfig6")),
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
    const UNSAFE: &str = "the edit would change other parts of the file, so it was not saved";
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
            Err(UNSAFE.into())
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
    json::set(&mut want, key, raw.clone()).map_err(|at| format!("«{at}» no es un grupo de ajustes"))?;
    let after = match format {
        Format::Json => json::edit(before, key, raw.as_ref()),
        Format::Toml => tomlb::edit(before, key, raw.as_ref()),
        _ => yaml::edit(before, key, raw.as_ref()),
    }?;
    if reader::parse_text(format, &after)? == want {
        Ok(after)
    } else {
        Err(UNSAFE.into())
    }
}

/// The program that writes root-owned files. Only the installed copy: one in
/// a folder the user can write to must never run as root.
fn helper() -> Result<String> {
    ["/usr/lib/dial/dial-helper", "/usr/local/lib/dial/dial-helper"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .map(str::to_string)
        .ok_or(Error::NoHelper)
}

//! Decides whether a setting can be changed safely on this machine.
//!
//! KDE changes between versions: keys move, change type or disappear. What
//! Dial ships (titles, options, limits) was written against known versions,
//! so it is compared with what is installed. Anything that doesn't match is
//! shown but locked, with a way into KDE's own page.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::descriptor::{Category, Descriptor, Format, Kind, Setting, Source};
use crate::fsutil;
use crate::tr;

/// Why a setting can be seen but not changed from here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lock {
    /// Its type or its choices are not the ones Dial knows.
    Changed,
    /// The installed version no longer has it.
    Gone,
    /// This major version of Plasma keeps settings in another way.
    Plasma(u32),
    /// Needs the administrator's password.
    Admin,
    /// The program that applies it is not installed.
    Tool(String),
    /// In a file nobody describes; the user can allow editing it.
    Undescribed,
}

impl std::fmt::Display for Lock {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&match self {
            Lock::Changed => tr!("Tu versión de KDE guarda este ajuste de otra forma"),
            Lock::Gone => tr!("Tu versión de KDE ya no tiene este ajuste"),
            Lock::Plasma(v) => tr!("Dial solo cambia ajustes de Plasma 6 y este equipo tiene Plasma {}", v),
            Lock::Admin => tr!("Necesita la contraseña de administrador"),
            Lock::Tool(t) => tr!("Falta el programa «{}»", t),
            Lock::Undescribed => tr!("Ningún programa describe este archivo"),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(t: &str) -> Option<Self> {
        let mut p = t.trim().split('.').map(|x| x.parse().ok());
        Some(Version(p.next()??, p.next()??, p.next().flatten().unwrap_or(0)))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The installed Plasma. The session file names it without starting anything.
pub fn plasma_version(root: &Path) -> Option<Version> {
    let found = ["usr/share/wayland-sessions", "usr/share/xsessions"]
        .iter()
        .flat_map(|d| std::fs::read_dir(root.join(d)).into_iter().flatten().flatten())
        .filter(|e| e.file_name().to_string_lossy().starts_with("plasma"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .find_map(|t| Version::parse(t.lines().find_map(|l| l.strip_prefix("X-KDE-PluginInfo-Version="))?));
    // Some distributions ship the session file apart from the desktop.
    let found = found.or_else(|| {
        let t = std::fs::read_to_string(root.join("usr/share/metainfo/org.kde.plasmashell.metainfo.xml")).ok()?;
        Version::parse(t.split_once("<release version=\"")?.1.split('"').next()?)
    });
    found.or_else(|| {
        let real = root == Path::new("/") && fsutil::which("plasmashell").is_some();
        let argv = ["env", "QT_QPA_PLATFORM=offscreen", "plasmashell", "--version"].map(str::to_string);
        let out = real.then(|| crate::backend::command::run(&argv, crate::backend::command::READ_TIMEOUT));
        Version::parse(out?.ok()?.rsplit(' ').next()?)
    })
}

/// How a setting looked in one or more versions of Plasma.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub kind: Kind,
    /// Values of an enum, in order.
    pub options: Vec<String>,
    pub until: Version,
}

/// `data/plasma.tsv`: every KDE setting of the versions Dial was tested with.
#[derive(Debug, Default)]
pub struct Known {
    seen: HashMap<String, HashMap<String, Vec<Seen>>>,
    pub newest: Version,
}

impl Known {
    pub fn shipped() -> Self {
        Known::parse(&crate::data::text("plasma.tsv").unwrap_or_default())
    }

    fn parse(text: &str) -> Self {
        let mut k = Known::default();
        for l in text.lines().filter(|l| !l.starts_with('#')) {
            let mut c = l.split('\t');
            let (Some(app), Some(id), Some(kind), Some(until)) = (c.next(), c.next(), c.next(), c.next()) else {
                continue;
            };
            let (Ok(kind), Some(until)) = (serde_json::from_str(&format!("\"{kind}\"")), Version::parse(until)) else {
                continue;
            };
            k.newest = k.newest.max(until);
            let options = c.next().unwrap_or("").split('|').filter(|o| !o.is_empty());
            let seen = Seen {
                kind,
                options: options.map(str::to_string).collect(),
                until,
            };
            k.seen
                .entry(app.into())
                .or_default()
                .entry(id.into())
                .or_default()
                .push(seen);
        }
        k
    }

    pub fn get(&self, app: &str, id: &str) -> &[Seen] {
        self.seen.get(app).and_then(|a| a.get(id)).map_or(&[], Vec::as_slice)
    }

    /// How it was in the newest version tested, if it was there.
    pub fn newest(&self, app: &str, id: &str) -> Option<&Seen> {
        self.get(app, id).iter().find(|s| s.until == self.newest)
    }

    /// The settings of `app` that were there in the newest version tested.
    pub fn latest<'a>(&'a self, app: &str) -> impl Iterator<Item = (&'a str, &'a Seen)> {
        let all = self.seen.get(app).into_iter().flatten();
        all.filter_map(|(id, v)| Some((id.as_str(), v.iter().find(|s| s.until == self.newest)?)))
    }

    pub fn apps(&self) -> impl Iterator<Item = &str> {
        self.seen.keys().map(String::as_str)
    }

    /// One table out of the catalogs of several versions.
    pub fn table(catalogs: &[(Version, Vec<Descriptor>)]) -> String {
        let mut rows: std::collections::BTreeMap<(String, String, String, String), Version> = Default::default();
        for (v, ds) in catalogs {
            for (d, s) in ds.iter().flat_map(|d| d.setting.iter().map(move |s| (d, s))) {
                if s.schema.is_none() || s.lock.is_some() {
                    continue;
                }
                let kind = serde_json::to_string(&s.kind).unwrap_or_default().replace('"', "");
                let at = rows.entry((d.app.id.clone(), s.id.clone(), kind, values(s).join("|")));
                let until = at.or_insert(*v);
                *until = (*until).max(*v);
            }
        }
        let versions: Vec<String> = catalogs.iter().map(|(v, _)| v.to_string()).collect();
        let mut out = format!(
            "# Settings of Plasma {}. Generated: see docs/PLASMA.md.\n",
            versions.join(", ")
        );
        for ((app, id, kind, options), until) in rows {
            out += &format!("{app}\t{id}\t{kind}\t{until}\t{options}\n");
        }
        out
    }
}

pub fn values(s: &Setting) -> Vec<String> {
    s.options.iter().map(|o| crate::value::plain(&o.value)).collect()
}

/// What is true for the whole machine.
#[derive(Debug, Default)]
pub struct Context {
    pub plasma: Option<Version>,
    pub known: Known,
    /// Programs that settings need and are not here.
    missing: HashSet<String>,
    /// "library key" pairs that were looked for and not found.
    unproven: HashSet<String>,
}

impl Context {
    pub fn new(plasma: Option<Version>, known: Known, unproven: HashSet<String>) -> Self {
        Context {
            plasma,
            known,
            missing: HashSet::new(),
            unproven,
        }
    }

    /// Looks once for each program that some setting runs.
    pub fn look_for_tools<'a>(&mut self, all: impl Iterator<Item = &'a Setting>, kconfig: bool) {
        let mut tools: HashSet<&str> = all.filter_map(tool).collect();
        if kconfig {
            tools.insert(KWRITE);
        }
        let gone = tools.into_iter().filter(|t| fsutil::which(t).is_none());
        self.missing = gone.map(str::to_string).collect();
    }

    /// `base` is the setting before any layer: what is installed.
    pub fn lock(&self, d: &Descriptor, src: Option<&Source>, base: Option<&Setting>, s: &Setting) -> Option<Lock> {
        if s.kind == Kind::Action {
            return None;
        }
        if let Some(l) = &s.lock {
            return Some(l.clone());
        }
        let src = src?;
        let asks = |w: &String| w.split_whitespace().any(|w| w == "pkexec" || w == "sudo");
        if src.root || s.auth || s.write.iter().chain(&s.unset).flatten().any(asks) {
            return Some(Lock::Admin);
        }
        let kde =
            src.format == Format::Kconfig || (d.app.category == Category::System && src.format != Format::Gsettings);
        if let Some(v) = self.plasma.filter(|v| kde && v.0 != 6) {
            return Some(Lock::Plasma(v.0));
        }
        if let Some(b) = base.filter(|b| b.schema.is_some()) {
            let seen = self.known.get(&d.app.id, &s.id);
            // Never seen: nothing was assumed about it, so nothing to doubt.
            if !seen.is_empty() && !seen.iter().any(|k| k.kind == b.kind) {
                return Some(Lock::Changed);
            }
        }
        if let Some(p) = &s.proof
            && self.unproven.contains(&proof_id(p, s))
        {
            return Some(Lock::Gone);
        }
        let need = match (&s.write, src.format) {
            (Some(_), _) => tool(s),
            (None, Format::Kconfig) => Some(KWRITE),
            _ => None,
        };
        need.filter(|t| self.missing.contains(*t)).map(|t| Lock::Tool(t.into()))
    }
}

const KWRITE: &str = "kwriteconfig6";

fn tool(s: &Setting) -> Option<&str> {
    let t = s.write.as_ref()?.first()?;
    (!t.starts_with('@')).then_some(t)
}

fn proof_id(p: &str, s: &Setting) -> String {
    format!("{p} {}", s.key.as_deref().unwrap_or(""))
}

/// Some KDE parts install no schema. The key names are still inside the
/// library that reads them, so that is where they are looked for.
pub fn unproven<'a>(root: &Path, settings: impl Iterator<Item = &'a Setting>) -> HashSet<String> {
    let mut libs: HashMap<&str, Option<Vec<u8>>> = HashMap::new();
    let mut out = HashSet::new();
    for s in settings {
        let (Some(p), Some(key)) = (s.proof.as_deref(), s.key.as_deref()) else {
            continue;
        };
        let lib = libs
            .entry(p)
            .or_insert_with(|| fsutil::library(root, p).and_then(|f| std::fs::read(f).ok()));
        if !lib.as_ref().is_some_and(|b| contains(b, key)) {
            out.insert(proof_id(p, s));
        }
    }
    out
}

/// Qt keeps strings in UTF-16 or in Latin-1.
fn contains(lib: &[u8], key: &str) -> bool {
    let wide: Vec<u8> = key.encode_utf16().flat_map(u16::to_le_bytes).collect();
    memchr::memmem::find(lib, &wide).is_some() || memchr::memmem::find(lib, key.as_bytes()).is_some()
}

/// Compares a setting with its schema as it is on disk right now: the
/// catalog in memory may be older than the last update of KDE.
pub fn recheck(base: &Setting) -> Result<(), Lock> {
    let Some(file) = base.schema.as_deref().map(PathBuf::from) else {
        return Ok(());
    };
    let text = std::fs::read_to_string(&file).map_err(|_| Lock::Gone)?;
    if file.extension().is_some_and(|x| x != "kcfg" && x != "xml") {
        return Ok(()); // a plugin's metadata: being there is enough
    }
    let now = crate::provider::kcfg::find(&text, base, file.extension().is_some_and(|x| x == "xml"));
    match now {
        None => Err(Lock::Gone),
        Some(n) if n.kind != base.kind || values(&n) != values(base) => Err(Lock::Changed),
        Some(_) => Ok(()),
    }
}

/// Last look at the text about to be stored: whatever the layers on top
/// say, KDE must be able to read it back as the type it declares.
pub fn fits(base: &Setting, text: &str) -> bool {
    if base.schema.is_none() {
        return true;
    }
    let t = text.trim();
    let within = |n: f64| base.min.is_none_or(|m| n >= m) && base.max.is_none_or(|m| n <= m);
    match base.kind {
        Kind::Bool => matches!(t, "true" | "false"),
        Kind::Int => t.parse::<i64>().is_ok_and(|n| within(n as f64)),
        Kind::Float => t.parse::<f64>().is_ok_and(within),
        Kind::Enum => values(base).iter().any(|v| v == t),
        _ => !text.contains(['\0', '\n']),
    }
}

/// Changes when KDE is updated: a saved catalog with another mark is old.
pub fn fingerprint(root: &Path) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    let mut dirs: Vec<PathBuf> = [
        "config.kcfg",
        "kwin",
        "kwin-wayland",
        "kwin/effects",
        "kwin/scripts",
        "wayland-sessions",
    ]
    .iter()
    .map(|d| root.join("usr/share").join(d))
    .collect();
    dirs.push(root.join("usr/share/applications"));
    for d in dirs {
        d.metadata().and_then(|m| m.modified()).ok().hash(&mut h);
    }
    // Packages can keep the date of a folder when they replace a file.
    for e in std::fs::read_dir(root.join("usr/share/config.kcfg"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if let Ok(m) = e.metadata() {
            (e.file_name(), m.len(), m.modified().ok()).hash(&mut h);
        }
    }
    h.finish()
}

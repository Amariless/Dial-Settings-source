//! Descriptor format: one document per app that says where its settings live
//! and how to show them. Generated providers (KDE, KWin, GSettings, Caelestia,
//! discovery) and hand-written TOML files all produce this same structure.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::guard::Lock;
use crate::lang::t;

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Descriptor {
    pub app: AppInfo,
    /// Places the settings are read from and written to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<Source>,
    /// The settings, in display order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setting: Vec<Setting>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppInfo {
    /// Unique, stable id, e.g. "caelestia". Used for overlays and the CLI.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: Category,
    /// Icon name from the icon theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Default topic (see nav.toml) for the settings. Projects and custom
    /// apps without one get a sidebar entry of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// Default page for settings that don't name one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The app is only shown when everything listed here exists.
    #[serde(default, skip_serializing_if = "Requires::is_empty")]
    pub requires: Requires,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// Desktop settings (KDE Plasma and friends).
    System,
    /// Settings that are normally changed with a command.
    Commands,
    /// Third-party projects detected on this machine, e.g. Caelestia.
    Projects,
    /// Config files found by scanning, with no known description.
    Discovered,
    /// Entries the user wrote by hand or with an LLM.
    #[default]
    Custom,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Requires {
    /// Paths that must exist. `~` and `$VARS` are expanded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Programs that must be in PATH.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    /// Commands that must exit with status 0: proves that the hardware or
    /// service is there, not just the program.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probe: Vec<Vec<String>>,
}

impl Requires {
    pub fn is_empty(&self) -> bool {
        is_default(self)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Id that settings use in their `source` field.
    pub id: String,
    pub format: Format,
    /// File path for file formats. `~` and `$VARS` are expanded.
    /// For dbus: the object path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Files read, in order, for keys missing from `path` (system-wide
    /// defaults). kconfig sources add the XDG config dirs by themselves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback: Vec<String>,
    /// Commands run after a successful write, each as an argv array.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apply: Vec<Vec<String>>,
    /// The file belongs to root: Dial shows it but never writes it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub root: bool,
    /// dbus only: "service interface", e.g. "org.kde.KWin org.kde.KWin.InputDevice".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// JSON or JSONC; comments and layout are kept.
    #[default]
    Json,
    Toml,
    /// Existing scalar values can be edited; layout is kept.
    Yaml,
    /// Generic INI. `group` is the section.
    Ini,
    /// `key value` or `key = value` lines without sections (kitty, mpv, ...).
    Keyvalue,
    /// KDE-style INI, written with kwriteconfig6 so running apps are told.
    Kconfig,
    /// GSettings: `group` is the schema, `key` the key.
    Gsettings,
    /// D-Bus properties on the session bus: `key` is the property.
    Dbus,
    /// No file: each setting has its own `read` and `write` commands.
    Command,
}

impl Format {
    pub fn is_file(self) -> bool {
        !matches!(self, Format::Command | Format::Dbus | Format::Gsettings)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// Unique within the descriptor, e.g. "bar.persistent".
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Overrides the app's topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// Page inside the topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Heading inside the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    /// Lower goes first within the page; unset counts as 0.
    #[serde(default, skip_serializing_if = "is_default")]
    pub order: i32,
    /// Extra search words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// Hidden until the user asks for advanced settings.
    #[serde(default, skip_serializing_if = "is_default")]
    pub advanced: bool,
    #[serde(rename = "type")]
    pub kind: Kind,
    /// Source id. May be omitted when the descriptor has a single source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// json/toml/yaml: dotted path; write "\\." for a dot inside a name.
    /// Other formats: the key or property name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// kconfig/ini: group (nested groups as an array). gsettings: schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupPath>,
    /// command: argv whose trimmed stdout is the current value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<Vec<String>>,
    /// command: argv that sets the value; "{value}" is replaced.
    /// action: the command to launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write: Option<Vec<String>>,
    /// argv that removes a value set with `write`, when the program has no
    /// value that means "none".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unset: Option<Vec<String>>,
    /// command: regex applied to the output; capture group 1 is the value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// Text that means true when it isn't "true", e.g. "enabled".
    /// Two words separated by "|" give the read and the write form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// Text that means false, same rules as `on`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<String>,
    /// The stored number is multiplied by this to show it (0.001: ms as s).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factor: Option<f64>,
    /// Value the program uses when the key is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// Shown after numbers, e.g. "px" or "%".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// enum: the allowed values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<EnumOption>,
    /// enum: options found on this machine. Either a built-in list name
    /// (see `dial options`) or an argv printing "value<TAB>label" lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options_from: Option<OptionsFrom>,
    /// Id of a bool setting in the same app; this one is dimmed while it's off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends: Option<String>,
    /// "app/setting" ids of similar settings elsewhere, shown as links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub takes_effect: TakesEffect,
    /// Could leave the screen or input unusable: reverted automatically
    /// unless the user confirms within a few seconds.
    #[serde(default, skip_serializing_if = "is_default")]
    pub confirm: bool,
    /// The command needs the administrator: Dial shows the value only.
    #[serde(default, skip_serializing_if = "is_default")]
    pub auth: bool,
    /// Runs after this setting is written, besides the source's `apply`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apply: Vec<Vec<String>>,
    /// "app/setting" ids that writing this one also changes, so that undoing
    /// it brings them back too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bundle: Vec<String>,
    /// Shows it with a visual editor instead of a plain control: gallery,
    /// titlebar, edges, screens, desktops or layouts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// "app/setting" ids that the visual editor also handles, so they don't
    /// take a row of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<String>,
    /// Library whose code must mention `key`. For KDE parts that install no
    /// schema: without the proof the setting is shown but not editable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
    /// The installed file that declares it. Set by providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub schema: Option<String>,
    /// Why it can't be changed. Worked out on this machine, never written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub lock: Option<Lock>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TakesEffect {
    #[default]
    Now,
    /// After restarting the app it belongs to.
    App,
    /// After logging in again.
    Session,
    Reboot,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bool,
    Int,
    Float,
    #[default]
    String,
    Enum,
    /// "#rrggbb", "#rrggbbaa" or KDE's "r,g,b".
    Color,
    Path,
    /// List of strings. Text formats store it comma-separated.
    List,
    /// KDE/Qt font description.
    Font,
    /// Keyboard shortcuts, as KDE writes them; a tab between several.
    Keys,
    /// Read-only text.
    Info,
    /// A button that runs `write`.
    Action,
    /// Any JSON value, edited as text.
    Raw,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnumOption {
    pub value: Value,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum OptionsFrom {
    Builtin(String),
    Command(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum GroupPath {
    One(String),
    Nested(Vec<String>),
}

impl GroupPath {
    pub fn parts(&self) -> Vec<String> {
        match self {
            GroupPath::One(g) => vec![g.clone()],
            GroupPath::Nested(v) => v.clone(),
        }
    }
}

impl Setting {
    pub fn group_parts(&self) -> Vec<String> {
        self.group.as_ref().map(GroupPath::parts).unwrap_or_default()
    }

    /// Names that usually hold credentials: never shown, logged or copied.
    pub fn looks_secret(&self) -> bool {
        is_secret_name(self.key.as_deref().unwrap_or(&self.id))
    }
}

pub fn is_secret_name(name: &str) -> bool {
    let n = name.to_lowercase();
    const WORDS: [&str; 12] = [
        "password",
        "passwd",
        "secret",
        "token",
        "apikey",
        "api_key",
        "api-key",
        "cookie",
        "credential",
        "privatekey",
        "accountsjson",
        "passphrase",
    ];
    WORDS.iter().any(|w| n.contains(w)) && !n.contains("maxtokens") && !n.contains("requirepassword")
}

impl EnumOption {
    pub fn translate(&mut self) {
        self.label = t(&self.label);
    }
}

fn each(texts: &mut [&mut Option<String>]) {
    for x in texts.iter_mut().filter_map(|x| x.as_mut()) {
        *x = t(x);
    }
}

impl Setting {
    pub fn translate(&mut self) {
        self.title = t(&self.title);
        each(&mut [&mut self.description, &mut self.page, &mut self.section, &mut self.unit]);
        self.options.iter_mut().for_each(EnumOption::translate);
        self.keywords.iter_mut().for_each(|k| *k = t(k));
    }
}

impl Descriptor {
    /// Puts Dial's own texts in the current language.
    pub fn translate(&mut self) {
        self.app.name = t(&self.app.name);
        each(&mut [&mut self.app.description, &mut self.app.page]);
        self.setting.iter_mut().for_each(Setting::translate);
    }

    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn source_for(&self, setting: &Setting) -> Option<&Source> {
        match &setting.source {
            Some(id) => self.source.iter().find(|s| &s.id == id),
            None if self.source.len() == 1 => self.source.first(),
            None => None,
        }
    }

    pub fn setting(&self, id: &str) -> Option<&Setting> {
        self.setting.iter().find(|s| s.id == id)
    }

    /// Structural problems that make settings unusable. Empty means valid.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for src in &self.source {
            if (src.format.is_file() || src.format == Format::Dbus) && src.path.is_none() {
                out.push(format!("source '{}': {:?} needs a path", src.id, src.format));
            }
            if src.format == Format::Dbus && src.interface.as_ref().is_none_or(|i| !i.contains(' ')) {
                out.push(format!(
                    "source '{}': dbus needs interface = \"service interface\"",
                    src.id
                ));
            }
        }
        for s in &self.setting {
            let at = format!("setting '{}'", s.id);
            if !seen.insert(&s.id) {
                out.push(format!("{at}: duplicate id"));
            }
            if s.kind == Kind::Enum && s.options.is_empty() && s.options_from.is_none() {
                out.push(format!("{at}: enum needs `options` or `options_from`"));
            }
            if let (Some(a), Some(b)) = (s.min, s.max)
                && a > b
            {
                out.push(format!("{at}: min is greater than max"));
            }
            if let Some(p) = &s.pattern
                && let Err(e) = regex_lite::Regex::new(p)
            {
                out.push(format!("{at}: bad pattern: {e}"));
            }
            if s.kind == Kind::Action {
                if s.write.as_ref().is_none_or(|w| w.is_empty()) {
                    out.push(format!("{at}: action needs `write`"));
                }
                continue;
            }
            let Some(src) = self.source_for(s) else {
                out.push(match &s.source {
                    Some(id) => format!("{at}: unknown source '{id}'"),
                    None => format!("{at}: needs `source` (descriptor has several or none)"),
                });
                continue;
            };
            match src.format {
                Format::Command => {
                    if s.read.as_ref().is_none_or(|r| r.is_empty()) {
                        out.push(format!("{at}: command settings need `read`"));
                    }
                }
                Format::Gsettings if s.group.is_none() => {
                    out.push(format!("{at}: gsettings needs `group` (the schema)"));
                }
                _ if s.key.is_none() => out.push(format!("{at}: needs `key`")),
                _ => {}
            }
            if let Some(d) = &s.depends
                && self.setting(d).is_none()
            {
                out.push(format!("{at}: depends on unknown setting '{d}'"));
            }
        }
        out
    }
}

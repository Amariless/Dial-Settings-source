//! User edits to a descriptor (titles, descriptions, hidden settings, order,
//! extra settings). Kept in a separate file so regenerating or updating the
//! base descriptor never loses them.

use std::collections::{BTreeMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::descriptor::{Category, Descriptor, EnumOption, Kind, OptionsFrom, Setting, Source, TakesEffect};

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    #[serde(default, skip_serializing_if = "AppPatch::is_empty")]
    pub app: AppPatch,
    /// Patches keyed by setting id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, SettingPatch>,
    /// Extra sources for the extra settings below.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<Source>,
    /// Settings added by the user, appended after the base ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setting: Vec<Setting>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

impl AppPatch {
    pub fn is_empty(&self) -> bool {
        *self == AppPatch::default()
    }
}

/// Every field is optional; only the ones present change the setting.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SettingPatch {
    #[serde(alias = "t", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(alias = "d", skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(alias = "p", skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(alias = "s", skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advanced: Option<bool>,
    /// Lower goes first within the page; unset counts as 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<i32>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factor: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<EnumOption>>,
    /// Short form of `options`: value = "label".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options_from: Option<OptionsFrom>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depends: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub related: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub takes_effect: Option<TakesEffect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apply: Option<Vec<Vec<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write: Option<Vec<String>>,
}

impl SettingPatch {
    pub fn is_empty(&self) -> bool {
        *self == SettingPatch::default()
    }

    fn apply_to(&self, s: &mut Setting) {
        macro_rules! set {
            ($($f:ident),*) => { $(if let Some(v) = &self.$f { s.$f = v.clone(); })* };
        }
        macro_rules! set_opt {
            ($($f:ident),*) => { $(if self.$f.is_some() { s.$f = self.$f.clone(); })* };
        }
        set!(
            title,
            order,
            advanced,
            kind,
            options,
            related,
            keywords,
            takes_effect,
            confirm,
            apply
        );
        set_opt!(
            description,
            topic,
            page,
            section,
            min,
            max,
            step,
            unit,
            factor,
            on,
            off,
            default,
            options_from,
            depends,
            write
        );
        if let Some(labels) = &self.labels {
            // Keep stored numbers as numbers ("0" -> 0) when the kind was int.
            let numeric = s.kind == Kind::Int || s.options.iter().any(|o| o.value.is_number());
            s.options = labels
                .iter()
                .map(|(k, v)| EnumOption {
                    value: match k.parse::<i64>() {
                        Ok(i) if numeric => i.into(),
                        _ => k.clone().into(),
                    },
                    label: v.as_str().map_or_else(|| v.to_string(), str::to_string),
                })
                .collect();
            s.kind = Kind::Enum;
        }
        if self.options_from.is_some() {
            s.kind = Kind::Enum;
        }
        // An empty string in an overlay clears the text.
        for f in [&mut s.description, &mut s.section, &mut s.depends] {
            if f.as_deref() == Some("") {
                *f = None;
            }
        }
    }
}

/// Result of applying an overlay: the descriptor plus the ids the user hid.
#[derive(Debug, Clone)]
pub struct Merged {
    pub descriptor: Descriptor,
    pub hidden: HashSet<String>,
    pub app_hidden: bool,
}

impl Overlay {
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.app.is_empty()
            && self.settings.values().all(SettingPatch::is_empty)
            && self.source.is_empty()
            && self.setting.is_empty()
    }

    /// Applies this layer on top of `m` (see [`merge`]).
    fn apply(&self, m: &mut Merged) {
        let d = &mut m.descriptor;
        macro_rules! app {
            ($($f:ident),*) => { $(if self.app.$f.is_some() { d.app.$f = self.app.$f.clone(); })* };
        }
        app!(icon, topic, page, description);
        if let Some(n) = &self.app.name {
            d.app.name = n.clone();
        }
        if let Some(c) = self.app.category {
            d.app.category = c;
        }
        if let Some(h) = self.app.hidden {
            m.app_hidden = h;
        }
        for src in &self.source {
            d.source.retain(|s| s.id != src.id);
            d.source.push(src.clone());
        }
        for extra in &self.setting {
            d.setting.retain(|s| s.id != extra.id);
            d.setting.push(extra.clone());
        }
        if self.settings.is_empty() {
            return;
        }
        for s in &mut d.setting {
            let Some(p) = self.settings.get(&s.id) else {
                continue;
            };
            p.apply_to(s);
            match p.hidden {
                Some(true) => drop(m.hidden.insert(s.id.clone())),
                Some(false) => drop(m.hidden.remove(&s.id)),
                None => {}
            }
        }
    }
}

/// Base descriptor with every layer applied in order: shipped curation
/// first, then the user's own edits.
pub fn merge<'a>(base: &Descriptor, layers: impl IntoIterator<Item = &'a Overlay>) -> Merged {
    let mut m = Merged {
        descriptor: base.clone(),
        hidden: HashSet::new(),
        app_hidden: false,
    };
    for l in layers {
        l.apply(&mut m);
    }
    m
}

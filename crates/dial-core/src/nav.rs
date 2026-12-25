//! Where everything goes on screen. Topics come from `data/nav.toml`
//! (replaceable with ~/.config/dial/nav.toml); each setting names its topic,
//! page and section, so reorganizing the app never touches code.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::descriptor::{AppInfo, Category, Setting};
use crate::engine::App;
use crate::lang::t;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Ref {
    pub app: String,
    pub setting: String,
}

impl Ref {
    pub fn new(app: impl Into<String>, setting: impl Into<String>) -> Self {
        Ref {
            app: app.into(),
            setting: setting.into(),
        }
    }

    /// Parses "app/setting".
    pub fn parse(s: &str) -> Option<Self> {
        s.split_once('/').map(|(a, b)| Ref::new(a, b))
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
struct File {
    #[serde(default)]
    group: Vec<Group>,
    #[serde(default)]
    topic: Vec<Topic>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Group {
    pub id: String,
    pub title: String,
}

/// Pages that go together inside a topic.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub title: String,
    pub pages: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Topic {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub group: String,
    /// Page order; pages not listed here follow in catalog order.
    #[serde(default, rename = "pages")]
    order: Vec<String>,
    /// Groups of pages, for topics with too many: first the block, then the
    /// page. One that no block names goes in the last.
    #[serde(default)]
    pub blocks: Vec<Block>,
    /// KDE's own module for each page; "" is for the pages not listed.
    #[serde(default)]
    pub modules: BTreeMap<String, String>,
    #[serde(skip)]
    pub pages: Vec<Page>,
}

impl Topic {
    pub fn module(&self, page: &str) -> Option<&str> {
        let m = self.modules.get(page).or_else(|| self.modules.get(""));
        m.map(String::as_str).filter(|m| !m.is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub title: String,
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Section {
    pub title: Option<String>,
    pub items: Vec<Item>,
}

/// A setting that depends on another one sits right below it, one level in.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub at: Ref,
    pub depth: u8,
}

impl Page {
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.sections.iter().flat_map(|s| &s.items)
    }

    pub fn refs(&self) -> Vec<Ref> {
        self.items().map(|i| i.at.clone()).collect()
    }

    fn add(&mut self, app: &str, s: &Setting, section: Option<String>) {
        let at = Ref::new(app, &s.id);
        if let Some(parent) = s.depends.as_ref() {
            let is_parent = |i: &Item| i.at.app == app && i.at.setting == *parent;
            for sec in &mut self.sections {
                if let Some(p) = sec.items.iter().position(is_parent) {
                    let depth = sec.items[p].depth;
                    let end = sec.items[p + 1..]
                        .iter()
                        .position(|i| i.depth <= depth)
                        .map_or(sec.items.len(), |n| p + 1 + n);
                    sec.items.insert(end, Item { at, depth: depth + 1 });
                    return;
                }
            }
        }
        let item = Item { at, depth: 0 };
        match self.sections.iter_mut().find(|x| x.title == section) {
            Some(x) => x.items.push(item),
            // Settings without a heading always open the page.
            None if section.is_none() => self.sections.insert(
                0,
                Section {
                    title: None,
                    items: vec![item],
                },
            ),
            None => self.sections.push(Section {
                title: section,
                items: vec![item],
            }),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Nav {
    pub groups: Vec<Group>,
    pub topics: Vec<Topic>,
}

pub const GENERAL: &str = "General";
const DISCOVERED: &str = "discovered";

/// Where a setting says it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub topic: String,
    pub page: String,
    pub section: Option<String>,
}

pub fn place(info: &AppInfo, s: &Setting) -> Place {
    let topic = s.topic.as_ref().or(info.topic.as_ref());
    let undescribed = info.category == Category::Discovered
        && s.topic.is_none()
        && info.topic.as_deref().unwrap_or(DISCOVERED) == DISCOVERED;
    // Undescribed files get one page each; their own structure becomes the
    // headings.
    if undescribed {
        return Place {
            topic: DISCOVERED.into(),
            page: info.name.clone(),
            section: s.section.clone().or(s.page.clone()),
        };
    }
    Place {
        topic: topic.cloned().unwrap_or_else(|| format!("app:{}", info.id)),
        page: s.page.as_deref().or(info.page.as_deref()).unwrap_or(GENERAL).into(),
        section: s.section.clone(),
    }
}

impl Nav {
    pub fn build(apps: &[App], user_file: Option<&str>, errors: &mut Vec<String>) -> Nav {
        let shipped = crate::data::text("nav.toml").unwrap_or_default();
        let file: File = user_file
            .and_then(|t| {
                toml::from_str(t)
                    .map_err(|e| errors.push(format!("nav.toml: {e}")))
                    .ok()
            })
            .unwrap_or_else(|| toml::from_str(&shipped).expect("data/nav.toml is valid"));
        let mut nav = Nav {
            groups: file.group,
            topics: file.topic,
        };
        // Copies of the shipped file keep their texts, so they work too.
        nav.groups.iter_mut().for_each(|g| g.title = t(&g.title));
        for x in &mut nav.topics {
            x.title = t(&x.title);
            x.description = t(&x.description);
            x.order.iter_mut().for_each(|p| *p = t(p));
            for b in &mut x.blocks {
                b.title = t(&b.title);
                b.pages.iter_mut().for_each(|p| *p = t(p));
            }
            x.modules = x.modules.iter().map(|(p, m)| (t(p), m.clone())).collect();
        }
        let mut all: Vec<(&App, &Setting)> = apps
            .iter()
            .filter(|a| a.shown())
            .flat_map(|a| a.visible().map(move |s| (a, s)))
            .collect();
        // A parent may come after its children in the catalog.
        all.sort_by_key(|(_, s)| (s.depends.is_some(), s.order));
        {
            for (app, s) in all {
                let info = &app.merged.app;
                let Place { topic, page, section } = place(info, s);
                let at = nav.topics.iter().position(|t| t.id == topic).unwrap_or_else(|| {
                    nav.topics.push(Topic {
                        id: topic,
                        title: info.name.clone(),
                        icon: info.icon.clone().unwrap_or_default(),
                        description: info.description.clone().unwrap_or_default(),
                        group: match info.category {
                            Category::Projects => "projects",
                            Category::Custom => "custom",
                            _ => "other",
                        }
                        .into(),
                        ..Default::default()
                    });
                    nav.topics.len() - 1
                });
                let pages = &mut nav.topics[at].pages;
                let p = pages.iter().position(|p| p.title == page).unwrap_or_else(|| {
                    pages.push(Page {
                        title: page,
                        sections: Vec::new(),
                    });
                    pages.len() - 1
                });
                pages[p].add(app.id(), s, section);
            }
        }
        nav.topics.retain(|t| !t.pages.is_empty());
        for t in &mut nav.topics {
            let order: Vec<&String> = t.blocks.iter().flat_map(|b| &b.pages).chain(&t.order).collect();
            let rank = |p: &Page| order.iter().position(|o| **o == p.title).unwrap_or(usize::MAX);
            t.pages.sort_by_key(rank);
            if let Some(last) = t.blocks.last() {
                let loose = t
                    .pages
                    .iter()
                    .filter(|p| t.blocks.iter().all(|b| !b.pages.contains(&p.title)));
                let loose: Vec<String> = loose.map(|p| p.title.clone()).collect();
                let last = last.title.clone();
                for b in &mut t.blocks {
                    b.pages.retain(|p| t.pages.iter().any(|x| x.title == *p));
                    if b.title == last {
                        b.pages.extend(loose.iter().cloned());
                    }
                }
                t.blocks.retain(|b| !b.pages.is_empty());
            }
        }
        let rank = |g: &str| nav.groups.iter().position(|x| x.id == g).unwrap_or(usize::MAX);
        nav.topics.sort_by_key(|t| rank(&t.group));
        nav
    }

    /// The block of a page and where that block starts.
    pub fn block(&self, topic: usize, page: usize) -> Option<(usize, usize)> {
        let mut start = 0;
        for (i, b) in self.topics.get(topic)?.blocks.iter().enumerate() {
            if page < start + b.pages.len() {
                return Some((i, start));
            }
            start += b.pages.len();
        }
        None
    }

    /// (topic index, page index) that shows a setting.
    pub fn locate(&self, r: &Ref) -> Option<(usize, usize)> {
        self.topics.iter().enumerate().find_map(|(t, topic)| {
            topic
                .pages
                .iter()
                .position(|p| p.items().any(|i| i.at == *r))
                .map(|p| (t, p))
        })
    }
}

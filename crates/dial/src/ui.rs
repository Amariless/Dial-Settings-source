//! Connects the window to the service. Holds what is being shown; every
//! value comes from the service and every change goes through it.

#[path = "frame.rs"]
mod frame;
#[path = "views.rs"]
mod views;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dial_core::backend::command;
use dial_core::engine::{fold, options_of};
use dial_core::nav::place;
use dial_core::provider::modules;
use dial_core::value::{find_option, plain};
use dial_core::{
    EnumOption, Event, Kind, Lock, Paths, Reading, Ref, Request, Service, Setting, Snapshot, data, lang, tr,
};
use serde_json::Value;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::theme::{self, Prefs};
use crate::{Actions, Choice, Draft, MainWindow, Page, Row, Topic, icons};

type Values = HashMap<Ref, Result<Reading, String>>;

/// One line of the list; the model of rows follows it index by index.
#[derive(Clone, PartialEq)]
enum Line {
    Heading(String),
    Item(Item),
    More(usize),
}

#[derive(Clone, PartialEq)]
struct Item {
    at: Ref,
    depth: u8,
    children: usize,
    expanded: bool,
    first: bool,
    last: bool,
    hidden: bool,
    /// Search results say where they live.
    context: bool,
}

/// What the open option list is for.
enum Picking {
    Setting(Ref),
    Topic,
    /// What one edge of the screen does.
    Edge(Ref, usize),
    /// A keyboard layout to add.
    Layout(Ref),
}

struct Ui {
    win: MainWindow,
    service: Service,
    snap: Arc<Snapshot>,
    prefs: Prefs,
    topic: usize,
    page: usize,
    query: String,
    advanced: bool,
    editing: bool,
    lines: Vec<Line>,
    rows: Rc<VecModel<Row>>,
    values: Values,
    /// Writes on their way: older readings must not undo what's on screen.
    writing: HashMap<Ref, usize>,
    errors: HashMap<Ref, String>,
    options: HashMap<Ref, Vec<EnumOption>>,
    segments: HashMap<Ref, ModelRc<SharedString>>,
    icons: HashMap<String, (slint::Image, bool)>,
    /// Groups the user opened or closed by hand.
    expanded: HashMap<Ref, bool>,
    marked: Option<Ref>,
    picking: Option<Picking>,
    coloring: Option<Ref>,
    drafting: Option<Ref>,
    /// Where to go once the catalog arrives.
    goto: Option<String>,
    toast: Timer,
    countdown: Timer,
    views: views::Views,
    /// Keys of shortcuts, ready to draw.
    caps: HashMap<String, ModelRc<SharedString>>,
    /// Only lines with these words, on long pages.
    filter: String,
    soon: Timer,
    limit: Timer,
    fitted: bool,
    /// When the values on screen were last asked for.
    asked: Instant,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Runs `f` with the state. Slint may call back while a property is being
/// set; those nested calls are queued instead of failing.
fn with(f: impl FnOnce(&mut Ui) + 'static) {
    UI.with(|u| match u.try_borrow_mut() {
        Ok(mut u) => {
            if let Some(u) = u.as_mut() {
                f(u)
            }
        }
        Err(_) => Timer::single_shot(Duration::ZERO, move || with(f)),
    })
}

pub struct Start {
    pub search: Option<String>,
    /// "topic", "topic/page" or "app/setting".
    pub goto: Option<String>,
}

pub fn run(start: Start) -> Result<(), Box<dyn std::error::Error>> {
    let win = MainWindow::new()?;
    // Before anything writes a text.
    let prefs = Prefs::load();
    frame::speak(&prefs.language);
    slint::set_xdg_app_id("io.github.Amariless.DialSettings")?;
    let theme_error = theme::apply(&win, &prefs).err();
    win.set_version(env!("CARGO_PKG_VERSION").into());
    connect(&win);
    win.window().on_winit_window_event(|_, e| {
        if matches!(e, WindowEvent::Focused(true) | WindowEvent::CursorEntered { .. }) {
            with(|u| u.look_again());
        }
        EventResult::Propagate
    });

    let mut paths = Paths::from_env();
    if let Some(me) = crate::cli::myself() {
        paths.guardian = vec![me, "guard".into()];
    }
    paths.watch = vec![theme::user_dir(), theme::caelestia_scheme()];
    let service = Service::start(paths, |e| {
        // Fails only while closing.
        let _ = slint::invoke_from_event_loop(move || with(|u| u.event(e)));
    });
    let rows = Rc::new(VecModel::default());
    win.set_rows(ModelRc::from(rows.clone()));
    let query = start.search.unwrap_or_default();
    win.set_query(query.as_str().into());
    let weak = win.as_weak();
    UI.set(Some(Ui {
        win,
        service,
        snap: Arc::default(),
        topic: 0,
        page: 0,
        query,
        advanced: prefs.advanced,
        prefs,
        editing: false,
        lines: Vec::new(),
        rows,
        values: HashMap::new(),
        writing: HashMap::new(),
        errors: HashMap::new(),
        options: HashMap::new(),
        segments: HashMap::new(),
        icons: HashMap::new(),
        expanded: HashMap::new(),
        marked: None,
        picking: None,
        coloring: None,
        drafting: None,
        goto: start.goto,
        toast: Timer::default(),
        countdown: Timer::default(),
        views: Default::default(),
        caps: HashMap::new(),
        filter: String::new(),
        soon: Timer::default(),
        limit: Timer::default(),
        fitted: false,
        asked: Instant::now(),
    }));
    with(move |u| {
        u.win.set_advanced(u.advanced);
        u.dress();
        if !frame::welcomed().exists() && u.goto.is_none() && u.query.is_empty() {
            u.show_welcome();
        }
        u.look_for_update();
        if let Some(e) = theme_error {
            u.say(&e, true, false);
        }
    });
    let win = weak.upgrade().expect("the window was just made");
    win.run()?;
    // Stops the service, which reverts a change nobody confirmed.
    drop(UI.take());
    Ok(())
}

fn connect(win: &MainWindow) {
    let a = win.global::<Actions>();
    a.on_topic(|i| with(move |u| u.open(i as usize, 0)));
    a.on_page(|i| {
        with(move |u| {
            let start = u.snap.nav.block(u.topic, u.page).map_or(0, |b| b.1);
            u.open(u.topic, start + i as usize);
        })
    });
    a.on_block(|i| {
        with(move |u| {
            let blocks = u.snap.nav.topics.get(u.topic).map(|t| &t.blocks[..i as usize]);
            let start = blocks.into_iter().flatten().map(|b| b.pages.len()).sum();
            u.open(u.topic, start);
        })
    });
    a.on_search(|q| with(move |u| u.search(&q)));
    a.on_set_bool(|i, v| with(move |u| u.set(i, v.into())));
    a.on_set_number(|i, v| with(move |u| u.set_number(i, v)));
    a.on_set_text(|i, t| with(move |u| u.set(i, t.as_str().into())));
    a.on_set_index(|i, n| with(move |u| u.set_index(i, n as usize)));
    a.on_window(|b| with(move |u| u.window(&b)));
    a.on_resized(|| {
        with(|u| {
            // Its screen is known once it's shown.
            if !u.fitted {
                u.fitted = u.fit();
            }
            u.round();
        })
    });
    a.on_welcome(|what, i| with(move |u| u.welcome(&what, i.max(0) as usize)));
    a.on_open_update(frame::open_releases);
    a.on_act(|i, what, a, b| with(move |u| u.act(i, &what, a, b)));
    a.on_act_text(|i, what, a, t| with(move |u| u.act_text(i, &what, a, &t)));
    a.on_capture(|i| with(move |u| u.start_capture(i)));
    a.on_pressed(|t, ctrl, alt, shift, meta| with(move |u| u.pressed(&t, ctrl, alt, shift, meta)));
    a.on_stop_capture(|| with(|u| u.stop_capture()));
    a.on_filter_page(|t| {
        with(move |u| {
            u.filter = t.to_string();
            u.layout();
            u.load();
            u.win.invoke_scroll_to(0.0);
        })
    });
    a.on_reset(|i| with(move |u| u.reset(i)));
    a.on_run(|i| with(move |u| u.run_action(i)));
    a.on_leave(|i| with(move |u| u.leave(i)));
    a.on_open_kde(|| with(|u| u.open_kde(None)));
    a.on_expand(|i| with(move |u| u.expand(i)));
    a.on_go_to(|i| with(move |u| u.item(i).into_iter().for_each(|r| u.reveal(&r))));
    a.on_go_related(|i| with(move |u| u.related(i)));
    a.on_browse(|i| with(move |u| u.browse(i)));
    a.on_open_picker(|i| with(move |u| u.open_picker(i)));
    a.on_filter_choices(|t| with(move |u| u.show_choices(&t)));
    a.on_choose(|i| with(move |u| u.choose(i as usize)));
    a.on_close_picker(|| with(|u| u.win.set_picker_open(false)));
    a.on_pick_topic(|| {
        with(|u| {
            u.picking = Some(Picking::Topic);
            u.win.set_picker_title(tr!("Apartado").into());
            u.show_choices("");
            u.win.set_picker_open(true);
        })
    });
    a.on_open_color(|i| with(move |u| u.open_color(i)));
    a.on_pick_color(|c| with(move |u| u.pick_color(c)));
    a.on_confirm(|keep| with(move |u| u.service.send(Request::Confirm(keep))));
    a.on_undo(|| with(|u| u.service.send(Request::Undo)));
    a.on_rescan(|| {
        with(|u| {
            u.service.send(Request::Rescan);
            u.say(&tr!("Buscando programas y ajustes nuevos"), false, false);
        })
    });
    a.on_toggle_advanced(|| {
        with(|u| {
            u.advanced = !u.advanced;
            u.win.set_advanced(u.advanced);
            u.layout();
            u.load();
        })
    });
    a.on_toggle_editing(|| {
        with(|u| {
            u.editing = !u.editing;
            u.win.set_editing(u.editing);
            u.layout();
            u.load();
        })
    });
    a.on_edit(|i| with(move |u| u.edit(i)));
    a.on_hide(|i| with(move |u| u.hide(i)));
    a.on_move(|i, by| with(move |u| u.move_item(i, by)));
    a.on_save_draft(|d| with(move |u| u.save_draft(d)));
    a.on_restore_draft(|| with(|u| u.restore_draft()));
    a.on_open_add(|| with(|u| u.win.set_overlay("add".into())));
    a.on_copy_guide(|| with(|u| u.copy(data::text("llm-guide.md").unwrap_or_default())));
    a.on_check_descriptor(|t| crate::add::check(&t).0.into());
    a.on_add_descriptor(|t| match crate::add::save(&t) {
        Ok(id) => {
            with(move |u| {
                u.goto = Some(format!("app:{id}"));
                u.service.send(Request::Rescan);
                u.say(&tr!("Añadido"), false, false);
            });
            "".into()
        }
        Err(e) => e.into(),
    });
    a.on_open_folder(|| {
        let dir = dial_core::fsutil::expand("$DIAL_CONFIG_DIR/descriptors");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    });
    a.on_hsv(|h, s, v| Color::from_hsva(h, s, v, 1.0));
}

impl Ui {
    // ---- events from the service ----

    fn event(&mut self, e: Event) {
        match e {
            Event::Catalog(s) => self.catalog(s),
            Event::Ready => {
                // Finding it needed the full scan.
                if let Some(g) = self.goto.take()
                    && !self.go(&g)
                {
                    self.say(&tr!("No encuentro «{}»", g), true, false);
                }
                let n: usize = self
                    .snap
                    .apps
                    .iter()
                    .filter(|a| a.shown())
                    .map(|a| a.visible().count())
                    .sum();
                let apps = self.snap.apps.iter().filter(|a| a.shown()).count();
                let mut t = tr!("{} ajustes de {} programas y componentes.", n, apps);
                for p in &self.snap.problems {
                    t += &format!("\n{p}");
                }
                self.win.set_summary(t.into());
            }
            Event::Values(v) => {
                for (r, value) in v {
                    if !self.writing.contains_key(&r) {
                        self.values.insert(r, value);
                    }
                }
                self.layout();
            }
            Event::Options(r, v) => {
                self.options.insert(r.clone(), v);
                if matches!(&self.picking, Some(Picking::Setting(p) | Picking::Layout(p)) if *p == r) {
                    self.show_choices("");
                }
                self.refresh();
            }
            Event::Written {
                target,
                error,
                warnings,
                undone,
            } => self.written(target, error, warnings, undone),
            Event::ConfirmNeeded { target, seconds } => {
                self.win.set_confirm_what(self.title(&target).into());
                self.win.set_confirm_seconds(seconds as i32);
                // Only counts on screen: the service is the one that reverts.
                self.countdown.start(TimerMode::Repeated, Duration::from_secs(1), || {
                    with(|u| u.win.set_confirm_seconds((u.win.get_confirm_seconds() - 1).max(1)))
                });
            }
            Event::ConfirmDone { .. } => {
                self.countdown.stop();
                self.win.set_confirm_seconds(0);
            }
            Event::CanUndo(v) => self.win.set_can_undo(v),
            Event::FilesChanged => {
                self.restyle();
                self.load();
            }
        }
    }

    fn catalog(&mut self, snap: Arc<Snapshot>) {
        // Stay where the user is, by name: positions may have changed.
        let here = self.snap.nav.topics.get(self.topic).map(|t| {
            let page = t.pages.get(self.page).map(|p| p.title.clone());
            (t.id.clone(), page)
        });
        self.snap = snap;
        self.segments.clear();
        let topics = &self.snap.nav.topics;
        (self.topic, self.page) = here
            .and_then(|(id, page)| {
                let t = topics.iter().position(|t| t.id == id)?;
                let p = topics[t].pages.iter().position(|p| Some(&p.title) == page.as_ref());
                Some((t, p.unwrap_or(0)))
            })
            .unwrap_or((0, 0));

        let mut last = String::new();
        let mut list = Vec::with_capacity(topics.len());
        for t in topics {
            let group = match last == t.group {
                true => String::new(),
                false => {
                    let g = self.snap.nav.groups.iter().find(|g| g.id == t.group);
                    g.map(|g| g.title.clone()).unwrap_or_default()
                }
            };
            last = t.group.clone();
            let (icon, tinted) = self
                .icons
                .entry(t.icon.clone())
                .or_insert_with(|| icons::load(&t.icon))
                .clone();
            list.push(Topic {
                id: t.id.as_str().into(),
                title: t.title.as_str().into(),
                icon,
                tinted,
                group: group.into(),
            });
        }
        self.win.set_topics(ModelRc::new(VecModel::from(list)));
        if let Some(g) = self.goto.clone()
            && self.go(&g)
        {
            self.goto = None;
            return;
        }
        self.show_place();
        self.layout();
        self.load();
    }

    fn written(&mut self, r: Ref, error: Option<String>, warnings: Vec<String>, undone: bool) {
        if let Some(n) = self.writing.get_mut(&r) {
            *n -= 1;
            if *n == 0 {
                self.writing.remove(&r);
            }
        }
        let title = self.title(&r);
        match error {
            Some(e) => {
                self.say(&format!("{title}: {e}"), true, false);
                self.errors.insert(r, e);
            }
            None => {
                self.errors.remove(&r);
                if self.win.get_message_bad() {
                    self.win.set_message("".into());
                }
                if undone {
                    self.say(&tr!("Deshecho: {}", title), false, false);
                } else if let Some(w) = warnings.first() {
                    self.say(&tr!("{} se guardó, pero no se pudo aplicar: {}", title, w), true, true);
                }
            }
        }
        self.restyle();
        self.load();
    }

    /// Dial's own page edits dial.toml, so changes to it land here.
    fn restyle(&mut self) {
        let prefs = Prefs::load();
        if prefs.advanced != self.prefs.advanced {
            self.advanced = prefs.advanced;
            self.win.set_advanced(self.advanced);
            self.layout();
        }
        if let Err(e) = theme::apply(&self.win, &prefs) {
            self.say(&e, true, false);
        }
        let spoken = std::mem::replace(&mut self.prefs, prefs).language;
        self.dress();
        if spoken != self.prefs.language {
            frame::speak(&self.prefs.language);
            self.options.clear();
            self.service.send(Request::Rescan);
            if self.win.get_welcoming() {
                self.show_welcome();
            }
        }
    }

    // ---- navigation ----

    fn open(&mut self, topic: usize, page: usize) {
        self.query.clear();
        self.win.set_query("".into());
        self.marked = None;
        self.filter.clear();
        self.win.set_page_filter("".into());
        (self.topic, self.page) = (topic, page);
        self.show_place();
        self.layout();
        self.load();
        self.win.invoke_scroll_to(0.0);
    }

    fn show_place(&mut self) {
        let Some(t) = self.snap.nav.topics.get(self.topic) else {
            return;
        };
        self.win.set_topic(self.topic as i32);
        self.win.set_topic_title(t.title.as_str().into());
        self.win.set_topic_description(t.description.as_str().into());
        let entry = |title: &str, count: usize| Page {
            title: title.into(),
            count: count.to_string().into(),
        };
        let size = |p: &dial_core::nav::Page| p.items().count();
        let (block, start) = self.snap.nav.block(self.topic, self.page).unwrap_or((0, 0));
        let within = t.blocks.get(block).map_or(t.pages.len(), |b| b.pages.len());
        let pages: Vec<Page> = t.pages[start..start + within]
            .iter()
            .map(|p| entry(&p.title, size(p)))
            .collect();
        let mut from = 0;
        let mut blocks = Vec::new();
        for b in &t.blocks {
            let all = &t.pages[from..from + b.pages.len()];
            blocks.push(entry(&b.title, all.iter().map(size).sum()));
            from += b.pages.len();
        }
        self.win.set_block(0);
        self.win.set_blocks(ModelRc::new(VecModel::from(blocks)));
        self.win.set_block(block as i32);
        // Setting `page` first would point past the end of a shorter list.
        self.win.set_page(0);
        self.win.set_pages(ModelRc::new(VecModel::from(pages)));
        self.win.set_page((self.page - start) as i32);
        self.win.set_has_kde(self.module_at(self.topic, self.page).is_some());
    }

    /// "topic", "topic/page" or "app/setting".
    fn go(&mut self, to: &str) -> bool {
        let (a, b) = to.split_once('/').map_or((to, None), |(a, b)| (a, Some(b)));
        let topics = &self.snap.nav.topics;
        if let Some(t) = topics.iter().position(|t| t.id == a) {
            // By its name on screen, or the original one, the same in every language.
            let named = |p: &dial_core::nav::Page, b: &str| p.title == b || lang::source(&p.title) == b;
            let p = b.map_or(Some(0), |b| topics[t].pages.iter().position(|p| named(p, b)));
            if let Some(p) = p {
                self.open(t, p);
                return true;
            }
        }
        // An added descriptor may live in one of the shipped topics.
        let first = |id: &str| {
            let app = self.snap.app(id).ok()?;
            Some(Ref::new(id, &app.visible().next()?.id))
        };
        let r = match a.strip_prefix("app:") {
            Some(id) => first(id),
            None => Ref::parse(to),
        };
        r.is_some_and(|r| {
            self.snap.nav.locate(&r).is_some() && {
                self.reveal(&r);
                true
            }
        })
    }

    /// Opens the page of a setting and points at it.
    fn reveal(&mut self, r: &Ref) {
        let Some((t, p)) = self.snap.nav.locate(r) else {
            return;
        };
        if self.snap.setting(r).is_ok_and(|(_, s)| s.advanced) && !self.advanced {
            self.advanced = true;
            self.win.set_advanced(true);
        }
        if let Some(parent) = self.parent(r) {
            self.expanded.insert(parent, true);
        }
        self.open(t, p);
        self.marked = Some(r.clone());
        self.refresh();
        let at = self.lines.iter().position(|l| matches!(l, Line::Item(i) if i.at == *r));
        if let Some(at) = at.filter(|a| *a > 4) {
            self.win.invoke_scroll_to(at as f32 / self.lines.len() as f32);
        }
        let r = r.clone();
        Timer::single_shot(Duration::from_secs(3), move || {
            with(move |u| {
                if u.marked.as_ref() == Some(&r) {
                    u.marked = None;
                    u.refresh();
                }
            })
        });
    }

    fn related(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let to = self.snap.setting(&r).ok().and_then(|(_, s)| {
            s.related
                .iter()
                .filter_map(|x| Ref::parse(x))
                .find(|x| self.snap.nav.locate(x).is_some())
        });
        if let Some(to) = to {
            self.reveal(&to);
        }
    }

    fn search(&mut self, q: &str) {
        self.query = q.trim().to_string();
        self.layout();
        self.load();
        self.win.invoke_scroll_to(0.0);
    }

    fn expand(&mut self, i: i32) {
        if let Some(Line::Item(it)) = self.lines.get(i as usize) {
            self.expanded.insert(it.at.clone(), !it.expanded);
            self.layout();
            self.load();
        }
    }

    // ---- the list ----

    /// Decides which lines there are and updates the model in place, so the
    /// control being used keeps its focus.
    fn layout(&mut self) {
        let lines = match self.query.is_empty() {
            true => self.page_lines(),
            false => self.search_lines(),
        };
        let same = |a: &Line, b: &Line| match (a, b) {
            (Line::Item(a), Line::Item(b)) => a.at == b.at,
            _ => a == b,
        };
        let head = self.lines.iter().zip(&lines).take_while(|(a, b)| same(a, b)).count();
        let tail = self.lines[head..]
            .iter()
            .rev()
            .zip(lines[head..].iter().rev())
            .take_while(|(a, b)| same(a, b))
            .count();
        let (gone, new) = (self.lines.len() - head - tail, lines.len() - head - tail);
        self.lines = lines;
        if head == 0 && tail == 0 {
            let all: Vec<Row> = (0..self.lines.len()).map(|i| self.row(i)).collect();
            self.rows.set_vec(all);
        } else {
            for _ in 0..gone {
                self.rows.remove(head);
            }
            for i in head..head + new {
                let row = self.row(i);
                self.rows.insert(i, row);
            }
        }
        self.refresh();
        // Counted without the filter, or it would take itself away.
        let size = self
            .snap
            .nav
            .topics
            .get(self.topic)
            .and_then(|t| t.pages.get(self.page));
        let long = self.query.is_empty() && size.is_some_and(|p| p.items().count() > 60);
        self.win.set_filterable(long);
        let text = match () {
            _ if !self.filter.is_empty() => tr!("Nada coincide. Prueba con otra palabra."),
            _ if !self.query.is_empty() => tr!("Nada coincide. Prueba con otra palabra."),
            _ if self.snap.apps.is_empty() => tr!("Buscando los ajustes del equipo…"),
            _ => tr!("Esta página está vacía."),
        };
        self.win.set_empty_text(text.into());
    }

    fn page_lines(&self) -> Vec<Line> {
        let Some((t, p)) = self
            .snap
            .nav
            .topics
            .get(self.topic)
            .and_then(|t| Some((t, t.pages.get(self.page)?)))
        else {
            return Vec::new();
        };
        let wanted = |r: &Ref| {
            self.advanced || self.editing || self.snap.setting(r).is_ok_and(|(_, s)| !s.advanced) || {
                // A hidden error or a change of the user's is never hidden.
                self.errors.contains_key(r)
            }
        };
        let absorbed = match self.editing {
            true => HashSet::new(),
            false => self.absorbed(p),
        };
        let words = fold(&self.filter);
        let matches = |r: &Ref, section: &str| {
            let title = self.title(r);
            let value = match self.values.get(r) {
                Some(Ok(v)) => v.effective().map(plain).unwrap_or_default(),
                _ => String::new(),
            };
            let t = fold(&format!("{title} {section} {value}"));
            words.split_whitespace().all(|w| t.contains(w))
        };
        let mut out = Vec::new();
        let mut advanced = 0;
        for sec in &p.sections {
            let mut block: Vec<Item> = Vec::new();
            let mut skip: Option<u8> = None;
            for (i, it) in sec.items.iter().enumerate() {
                if skip.is_some_and(|d| it.depth > d) {
                    advanced += !wanted(&it.at) as usize;
                    continue;
                }
                skip = None;
                if absorbed.contains(&it.at)
                    || !words.is_empty() && !matches(&it.at, sec.title.as_deref().unwrap_or(""))
                {
                    continue;
                }
                if !wanted(&it.at) {
                    advanced += 1;
                    continue;
                }
                let kids = sec.items[i + 1..].iter().take_while(|k| k.depth > it.depth);
                let children = kids.filter(|k| k.depth == it.depth + 1 && wanted(&k.at)).count();
                let open = self.editing
                    || *self
                        .expanded
                        .get(&it.at)
                        .unwrap_or(&(children <= 3 && self.is_on(&it.at)));
                if !open {
                    skip = Some(it.depth);
                }
                block.push(Item {
                    at: it.at.clone(),
                    depth: it.depth,
                    children,
                    expanded: open,
                    first: false,
                    last: false,
                    hidden: false,
                    context: false,
                });
            }
            push_block(&mut out, sec.title.clone(), block);
        }
        if self.editing {
            let hidden = self.snap.hidden_on(&t.id, &p.title);
            let block = hidden.into_iter().map(|at| single(at, true, false)).collect();
            push_block(&mut out, Some(tr!("Ocultos")), block);
        }
        if advanced > 0 {
            out.push(Line::More(advanced));
        }
        out
    }

    fn search_lines(&self) -> Vec<Line> {
        let mut out = Vec::new();
        let hits = self.snap.search(&self.query, 150);
        push_block(
            &mut out,
            None,
            hits.into_iter().map(|at| single(at, false, true)).collect(),
        );
        out
    }

    /// Asks for the values on screen, the ones they depend on and the option
    /// lists of this machine.
    /// Files say when they change; commands and D-Bus don't, so coming back
    /// from another window asks again.
    fn look_again(&mut self) {
        if self.asked.elapsed() > Duration::from_secs(2) {
            self.load();
        }
    }

    fn load(&mut self) {
        self.asked = Instant::now();
        let mut refs: Vec<Ref> = Vec::new();
        let mut seen: HashSet<Ref> = HashSet::new();
        let shown: Vec<Ref> = self.items().cloned().collect();
        for r in shown {
            if let Some(p) = self.parent(&r)
                && seen.insert(p.clone())
            {
                refs.push(p);
            }
            for w in self.companions(&r) {
                if seen.insert(w.clone()) {
                    refs.push(w);
                }
            }
            if seen.insert(r.clone()) {
                refs.push(r);
            }
        }
        for r in &refs {
            let dynamic = self.snap.setting(r).is_ok_and(|(_, s)| s.options_from.is_some());
            if dynamic && !self.options.contains_key(r) {
                self.service.send(Request::Options(r.clone()));
            }
        }
        if !refs.is_empty() {
            self.service.send(Request::Read(refs));
        }
    }

    fn refresh(&mut self) {
        for i in 0..self.lines.len() {
            let new = self.row(i);
            if self.rows.row_data(i).as_ref() != Some(&new) {
                self.rows.set_row_data(i, new);
            }
        }
    }

    fn row(&mut self, i: usize) -> Row {
        let it = match &self.lines[i] {
            Line::Heading(t) => {
                return Row {
                    kind: "heading".into(),
                    title: t.as_str().into(),
                    first: i == 0,
                    ..Default::default()
                };
            }
            Line::More(n) => {
                let title = match n {
                    1 => tr!("Mostrar un ajuste avanzado"),
                    n => tr!("Mostrar {} ajustes avanzados", n),
                };
                return Row {
                    kind: "more".into(),
                    title: title.into(),
                    ..Default::default()
                };
            }
            Line::Item(it) => it.clone(),
        };
        let snap = self.snap.clone();
        let Ok((app, s)) = snap.setting(&it.at) else {
            return Row::default();
        };
        let mut row = Row {
            title: s.title.as_str().into(),
            description: s.description.as_deref().unwrap_or("").into(),
            depth: if it.context { 0 } else { it.depth as i32 },
            children: it.children as i32,
            expanded: it.expanded,
            first: it.first,
            last: it.last,
            hidden: it.hidden,
            marked: self.marked.as_ref() == Some(&it.at),
            error: self.errors.get(&it.at).map(String::as_str).unwrap_or("").into(),
            disabled: self.parent(&it.at).is_some_and(|p| !self.is_on(&p)),
            ..Default::default()
        };
        if it.context {
            row.context = self.place_of(&it.at).into();
        }
        let mut notes: Vec<String> = Vec::new();
        if let Some(l) = &s.lock {
            row.locked = true;
            notes.push(l.to_string());
            row.exit = match l {
                Lock::Undescribed => "allow",
                _ if self.module(&it.at).is_some() => "kde",
                _ => "",
            }
            .into();
        }
        use dial_core::descriptor::TakesEffect as T;
        match s.takes_effect {
            T::Now => {}
            T::App => notes.push(tr!("Se aplica al reiniciar {}", app.merged.app.name)),
            T::Session => notes.push(tr!("Se aplica al volver a iniciar sesión")),
            T::Reboot => notes.push(tr!("Se aplica al reiniciar el equipo")),
        }
        if let Some((_, o)) = s
            .related
            .iter()
            .filter_map(|x| snap.setting(&Ref::parse(x)?).ok())
            .next()
        {
            row.related = tr!("Ver también: {}", o.title).into();
        }

        if s.kind == Kind::Action {
            row.kind = "action".into();
            row.text = tr!("Abrir").into();
            row.notes = notes.join(" · ").into();
            return row;
        }
        if s.looks_secret() {
            row.kind = "info".into();
            row.text = tr!("Oculto por seguridad").into();
            return row;
        }
        let reading = match self.values.get(&it.at) {
            Some(Ok(r)) => Some(r),
            Some(Err(e)) => {
                row.error = e.as_str().into();
                None
            }
            None => {
                row.loading = true;
                None
            }
        };
        let value = reading.and_then(Reading::effective).cloned().unwrap_or(Value::Null);
        row.modified = reading.is_some_and(Reading::modified);
        if reading.is_some_and(|r| r.locked) {
            row.locked = true;
            notes.push(tr!("Fijado por el sistema"));
        }
        let known = reading.is_some();
        self.fill(&mut row, &it.at, s, &value);
        // An empty control would look like "off" or "zero".
        if known && value.is_null() && matches!(s.kind, Kind::Bool | Kind::Int | Kind::Float) {
            notes.push(tr!("Sin definir: lo decide el programa"));
        }
        // What the other editors show can't be told in a line.
        if row.modified
            && matches!(s.view.as_deref(), None | Some("gallery"))
            && let Some(d) = reading_default(self.values.get(&it.at))
            && let Some(t) = self.describe(&it.at, s, &d)
        {
            notes.push(tr!("De fábrica: {}", t));
        }
        row.notes = notes.join(" · ").into();
        if known && !row.locked && !it.context && !self.editing {
            self.view(&mut row, &it.at, s, &value);
        }
        row
    }

    /// The control and its value.
    fn fill(&mut self, row: &mut Row, at: &Ref, s: &Setting, value: &Value) {
        let text = plain(value);
        row.text = text.as_str().into();
        match s.kind {
            Kind::Bool => {
                row.kind = "bool".into();
                row.checked = value.as_bool().unwrap_or(false);
            }
            Kind::Int | Kind::Float => {
                row.kind = "number".into();
                row.number = value.as_f64().unwrap_or(0.0) as f32;
                row.unit = s.unit.as_deref().unwrap_or("").into();
                let (min, max) = (s.min.unwrap_or(0.0), s.max.unwrap_or(0.0));
                let span = max - min;
                row.step = s.step.unwrap_or(match s.kind {
                    Kind::Float if span > 0.0 && span <= 5.0 => 0.05,
                    Kind::Float => 0.1,
                    _ => 1.0,
                }) as f32;
                // A slider for a range of thousands would be useless.
                row.ranged = s.min.is_some() && s.max.is_some() && span > 0.0 && span / row.step as f64 <= 1000.0;
                (row.min, row.max) = (min as f32, max as f32);
            }
            Kind::Enum => {
                let options = self.options_for(at, s);
                let current = find_option(&options, value).map(|o| o.label.clone());
                let index = options.iter().position(|o| Some(&o.label) == current.as_ref());
                let short = options.iter().map(|o| o.label.chars().count()).sum::<usize>() <= 26;
                row.index = index.map_or(-1, |i| i as i32);
                if s.options_from.is_none() && options.len() <= 3 && short {
                    row.kind = "segments".into();
                    row.options = self
                        .segments
                        .entry(at.clone())
                        .or_insert_with(|| {
                            let labels: Vec<SharedString> = options.iter().map(|o| o.label.as_str().into()).collect();
                            ModelRc::new(VecModel::from(labels))
                        })
                        .clone();
                } else {
                    row.kind = "select".into();
                    row.text = match current {
                        Some(l) => l.into(),
                        None if text.is_empty() => tr!("Sin definir").into(),
                        None => text.as_str().into(),
                    };
                }
            }
            Kind::Color => {
                row.kind = "color".into();
                row.swatch = color(&text).unwrap_or(Color::from_argb_u8(0, 0, 0, 0));
            }
            Kind::Font => {
                let mut p = text.split(',');
                row.kind = "font".into();
                let family = p.next().unwrap_or("").to_string();
                row.sample = family.as_str().into();
                row.number = p.next().and_then(|x| x.trim().parse().ok()).unwrap_or(0.0);
                row.text = match family.is_empty() {
                    true => tr!("Sin definir").into(),
                    false => family.into(),
                };
            }
            Kind::Keys => {
                row.kind = "keys".into();
                let caps = self.caps.entry(text);
                let caps = caps.or_insert_with_key(|t| ModelRc::new(VecModel::from(views::chips(t))));
                row.options = caps.clone();
            }
            Kind::Path => row.kind = "path".into(),
            Kind::Info => {
                row.kind = "info".into();
                if text.is_empty() {
                    row.text = tr!("Sin datos").into();
                }
            }
            Kind::String | Kind::List | Kind::Raw | Kind::Action => row.kind = "text".into(),
        }
    }

    // ---- changes ----

    fn set(&mut self, i: i32, v: Value) {
        if let Some(r) = self.item(i) {
            self.write(r, Some(v));
        }
    }

    fn set_number(&mut self, i: i32, v: f32) {
        let Some(r) = self.item(i) else { return };
        let snap = self.snap.clone();
        let Ok((_, s)) = snap.setting(&r) else { return };
        if s.kind == Kind::Font {
            return self.write_font(r, None, Some(v));
        }
        // Back from f32 without its noise: 0.1, not 0.10000000149.
        let v = (v as f64 * 1e4).round() / 1e4;
        let v = v.clamp(s.min.unwrap_or(f64::MIN), s.max.unwrap_or(f64::MAX));
        self.write(r, serde_json::Number::from_f64(v).map(Value::Number));
    }

    fn set_index(&mut self, i: i32, n: usize) {
        let Some(r) = self.item(i) else { return };
        let snap = self.snap.clone();
        let Ok((_, s)) = snap.setting(&r) else { return };
        if let Some(o) = self.options_for(&r, s).get(n) {
            self.write(r, Some(o.value.clone()));
        }
    }

    /// `None` goes back to the default.
    fn write(&mut self, r: Ref, v: Option<Value>) {
        // Shown at once; the reading that follows the write settles it.
        if let Some(Ok(reading)) = self.values.get_mut(&r) {
            reading.stored = v.clone();
        }
        self.errors.remove(&r);
        *self.writing.entry(r.clone()).or_default() += 1;
        self.service.send(Request::Write(r, v));
        self.layout();
    }

    /// Settings that change together, and are undone together.
    fn write_all(&mut self, list: Vec<(Ref, Option<Value>)>) {
        for (r, v) in &list {
            if let Some(Ok(reading)) = self.values.get_mut(r) {
                reading.stored = v.clone();
            }
            self.errors.remove(r);
        }
        if let Some((first, _)) = list.first() {
            *self.writing.entry(first.clone()).or_default() += 1;
            self.service.send(Request::WriteAll(list));
            self.layout();
        }
    }

    fn reset(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let mut all = vec![(r.clone(), None)];
        // What a visual editor shows goes back whole.
        if self.snap.setting(&r).is_ok_and(|(_, s)| s.view.is_some()) {
            let changed = self.companions(&r).into_iter().filter(|r| self.modified(r));
            all.extend(changed.map(|r| (r, None)));
        }
        match all.len() {
            1 => self.write(r, None),
            _ => self.write_all(all),
        }
    }

    fn run_action(&mut self, i: i32) {
        if let Some(r) = self.item(i) {
            self.service.send(Request::Write(r, None));
        }
    }

    /// The way out of a locked setting: KDE's page, or permission to edit.
    fn leave(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let snap = self.snap.clone();
        let Ok((app, s)) = snap.setting(&r) else { return };
        if s.lock != Some(Lock::Undescribed) {
            return self.open_kde(Some(&r));
        }
        let mut ov = app.overlay.clone();
        ov.app.editable = Some(true);
        self.service.send(Request::SaveOverlay(r.app.clone(), Box::new(ov)));
        self.say(
            &tr!(
                "Ya puedes cambiar «{}». Antes de cada cambio se guarda una copia",
                app.merged.app.name
            ),
            false,
            false,
        );
    }

    /// KDE's own page for a setting, if it is installed.
    fn module(&self, r: &Ref) -> Option<String> {
        let (t, p) = self.snap.nav.locate(r)?;
        self.module_at(t, p)
    }

    fn module_at(&self, t: usize, p: usize) -> Option<String> {
        self.snap.plasma?;
        let topic = self.snap.nav.topics.get(t)?;
        let id = topic.module(&topic.pages.get(p)?.title)?;
        modules::exists(id).then(|| id.to_string())
    }

    fn open_kde(&mut self, r: Option<&Ref>) {
        let id = match r {
            Some(r) => self.module(r),
            None => self.module_at(self.topic, self.page),
        };
        let started = modules::open(id.as_deref()).map(|argv| command::launch(&argv));
        if !matches!(started, Some(Ok(()))) {
            self.say(&tr!("No se pudo abrir Preferencias del sistema"), true, false);
        }
    }

    fn write_font(&mut self, r: Ref, family: Option<&str>, size: Option<f32>) {
        let now = match self.values.get(&r) {
            Some(Ok(v)) => v.effective().map(plain).unwrap_or_default(),
            _ => return,
        };
        let mut p: Vec<String> = now.split(',').map(str::to_string).collect();
        if p.len() < 2 {
            // The rest of a Qt font description, at its defaults.
            p = "Noto Sans,10,-1,5,400,0,0,0,0,0"
                .split(',')
                .map(str::to_string)
                .collect();
        }
        if let Some(f) = family {
            p[0] = f.into();
        }
        if let Some(s) = size.filter(|s| (4.0..=96.0).contains(s)) {
            p[1] = s.to_string();
        }
        self.write(r, Some(p.join(",").into()));
    }

    fn browse(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let now = match self.values.get(&r) {
            Some(Ok(v)) => v.effective().map(plain).unwrap_or_default(),
            _ => String::new(),
        };
        std::thread::spawn(move || {
            let at = dial_core::fsutil::expand(&now);
            let kind = match at.is_dir() {
                true => "--getexistingdirectory",
                false => "--getopenfilename",
            };
            let out = std::process::Command::new("kdialog").arg(kind).arg(&at).output();
            let picked = out.ok().filter(|o| o.status.success());
            let picked = picked.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            if let Some(p) = picked.filter(|p| !p.is_empty()) {
                let _ = slint::invoke_from_event_loop(move || with(|u| u.write(r, Some(p.into()))));
            }
        });
    }

    fn open_color(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let now = match self.values.get(&r) {
            Some(Ok(v)) => v.effective().map(plain).and_then(|t| color(&t)),
            _ => None,
        };
        let c = now.unwrap_or(Color::from_rgb_u8(61, 174, 233)).to_hsva();
        self.win.set_hue(c.hue);
        self.win.set_saturation(c.saturation);
        self.win.set_brightness(c.value);
        self.win.set_picker_title(self.title(&r).into());
        self.coloring = Some(r);
        self.win.set_overlay("color".into());
    }

    fn pick_color(&mut self, c: Color) {
        self.win.set_overlay("".into());
        let Some(r) = self.coloring.take() else { return };
        let mut hex = format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue());
        // The picker has no transparency: keep the one there was.
        if let Some(Ok(v)) = self.values.get(&r)
            && let Some(old) = v.effective().map(plain)
            && old.len() == 9
            && old.is_char_boundary(7)
        {
            hex += &old[7..];
        }
        self.write(r, Some(hex.into()));
    }

    // ---- option lists ----

    fn options_for(&self, r: &Ref, s: &Setting) -> Vec<EnumOption> {
        match &s.options_from {
            Some(_) => self.options.get(r).unwrap_or(&s.options).clone(),
            None => s.options.clone(),
        }
    }

    fn open_picker(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let snap = self.snap.clone();
        let Ok((_, s)) = snap.setting(&r) else { return };
        if s.kind == Kind::Font && !self.options.contains_key(&r) {
            // Lists every font of the system, so only when it's needed.
            let r = r.clone();
            std::thread::spawn(move || {
                let from = dial_core::descriptor::OptionsFrom::Builtin("fonts".into());
                let v = dial_core::options::cached(&from).to_vec();
                let _ = slint::invoke_from_event_loop(move || with(|u| u.event(Event::Options(r, v))));
            });
        }
        self.pick(Picking::Setting(r), &s.title);
    }

    fn pick(&mut self, what: Picking, title: &str) {
        self.win.set_picker_title(title.into());
        self.picking = Some(what);
        self.show_choices("");
        self.win.set_picker_open(true);
    }

    fn show_choices(&mut self, filter: &str) {
        let (all, current): (Vec<(String, String)>, Option<usize>) = match &self.picking {
            None => return,
            Some(Picking::Topic) => {
                let now = self.win.get_draft().topic;
                let titles: Vec<_> = self
                    .snap
                    .nav
                    .topics
                    .iter()
                    .map(|t| (t.title.clone(), String::new()))
                    .collect();
                let at = titles.iter().position(|t| t.0 == now.as_str());
                (titles, at)
            }
            Some(Picking::Edge(r, i)) => self.edge_choices(r, *i),
            Some(Picking::Setting(r) | Picking::Layout(r)) => {
                let Ok((_, s)) = self.snap.setting(r) else { return };
                let options = match s.kind {
                    Kind::Font => self.options.get(r).cloned().unwrap_or_default(),
                    _ => self.options_for(r, s),
                };
                let value = match self.values.get(r) {
                    Some(Ok(v)) => v.effective().cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                let value = match s.kind {
                    Kind::Font => plain(&value).split(',').next().unwrap_or("").into(),
                    _ => value,
                };
                let now = find_option(&options, &value).map(|o| o.value.clone());
                let at = options.iter().position(|o| Some(&o.value) == now.as_ref());
                (options.into_iter().map(|o| (o.label, plain(&o.value))).collect(), at)
            }
        };
        let fonts = match &self.picking {
            Some(Picking::Setting(r)) => self.snap.setting(r).is_ok_and(|(_, s)| s.kind == Kind::Font),
            _ => false,
        };
        let words = filter.to_lowercase();
        self.win.set_choice_total(all.len() as i32);
        let shown: Vec<Choice> = all
            .into_iter()
            .enumerate()
            .filter(|(_, (label, value))| {
                let t = format!("{label} {value}").to_lowercase();
                words.split_whitespace().all(|w| t.contains(w))
            })
            .map(|(i, (label, value))| Choice {
                // The stored value helps only when it isn't the label again.
                detail: if value.chars().count() > 24 || value.eq_ignore_ascii_case(&label) {
                    "".into()
                } else {
                    value.into()
                },
                family: if fonts { label.as_str().into() } else { "".into() },
                label: label.into(),
                index: i as i32,
                current: current == Some(i),
            })
            .collect();
        self.win.set_choices(ModelRc::new(VecModel::from(shown)));
    }

    fn choose(&mut self, i: usize) {
        self.win.set_picker_open(false);
        match self.picking.take() {
            None => {}
            Some(Picking::Topic) => {
                if let Some(t) = self.snap.nav.topics.get(i) {
                    let mut d = self.win.get_draft();
                    d.topic = t.title.as_str().into();
                    self.win.set_draft(d);
                }
            }
            Some(Picking::Edge(r, edge)) => self.choose_edge(&r, edge, i),
            Some(Picking::Layout(r)) => {
                let snap = self.snap.clone();
                let Ok((_, s)) = snap.setting(&r) else { return };
                if let Some(o) = self.options_for(&r, s).get(i) {
                    self.add_layout(&r, plain(&o.value));
                }
            }
            Some(Picking::Setting(r)) => {
                let snap = self.snap.clone();
                let Ok((_, s)) = snap.setting(&r) else { return };
                if s.kind == Kind::Font {
                    if let Some(o) = self.options.get(&r).and_then(|v| v.get(i)).cloned() {
                        self.write_font(r, Some(&plain(&o.value)), None);
                    }
                } else if let Some(o) = self.options_for(&r, s).get(i) {
                    self.write(r, Some(o.value.clone()));
                }
            }
        }
    }

    // ---- organizing ----

    fn patch(&mut self, r: &Ref, f: impl FnOnce(&mut dial_core::SettingPatch)) {
        let snap = self.snap.clone();
        let Ok(app) = snap.app(&r.app) else { return };
        let mut ov = app.overlay.clone();
        let p = ov.settings.entry(r.setting.clone()).or_default();
        f(p);
        if p.is_empty() {
            ov.settings.remove(&r.setting);
        }
        self.service.send(Request::SaveOverlay(r.app.clone(), Box::new(ov)));
    }

    fn hide(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let Ok(app) = self.snap.clone().app(&r.app).cloned() else {
            return;
        };
        let hidden = !app.hidden.contains(&r.setting);
        let shipped = app.shipped().hidden.contains(&r.setting);
        self.patch(&r, |p| p.hidden = (hidden != shipped).then_some(hidden));
    }

    fn move_item(&mut self, i: i32, by: i32) {
        let Some(r) = self.item(i) else { return };
        let snap = self.snap.clone();
        let Some(page) = snap.nav.topics.get(self.topic).and_then(|t| t.pages.get(self.page)) else {
            return;
        };
        let Some(plan) = crate::order::moved(page, &r, by) else {
            return;
        };
        // One file per app: gather the changes of each before saving.
        let mut overlays: HashMap<String, dial_core::Overlay> = HashMap::new();
        for (at, order, section) in plan {
            let Ok((app, s)) = snap.setting(&at) else { continue };
            if s.order == order && section.is_none() {
                continue;
            }
            let ov = overlays.entry(at.app.clone()).or_insert_with(|| app.overlay.clone());
            let p = ov.settings.entry(at.setting.clone()).or_default();
            p.order = Some(order);
            if let Some(t) = section {
                p.section = Some(t);
            }
        }
        for (app, ov) in overlays {
            self.service.send(Request::SaveOverlay(app, Box::new(ov)));
        }
    }

    fn edit(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        let snap = self.snap.clone();
        let Ok((app, s)) = snap.setting(&r) else { return };
        let base = app.base.setting(&s.id);
        let p = place(&app.merged.app, s);
        let topic = snap.nav.topics.iter().find(|t| t.id == p.topic);
        self.win.set_draft(Draft {
            title: s.title.as_str().into(),
            description: s.description.as_deref().unwrap_or("").into(),
            section: p.section.unwrap_or_default().into(),
            page: p.page.into(),
            topic: topic.map(|t| t.title.as_str()).unwrap_or("").into(),
            hidden: app.hidden.contains(&s.id),
            advanced: s.advanced,
            place: format!("{} · {}", app.merged.app.name, s.id).into(),
            original: base.map(|b| b.title.as_str()).unwrap_or("").into(),
        });
        self.drafting = Some(r);
        self.win.set_overlay("editor".into());
    }

    fn save_draft(&mut self, d: Draft) {
        self.win.set_overlay("".into());
        let Some(r) = self.drafting.take() else { return };
        let snap = self.snap.clone();
        let Ok(app) = snap.app(&r.app) else { return };
        let shipped = app.shipped();
        let Some(s) = shipped.descriptor.setting(&r.setting) else {
            return;
        };
        let was = place(&shipped.descriptor.app, s);
        let topic = snap.nav.topics.iter().find(|t| t.title == d.topic.as_str());
        let topic = topic.map_or(was.topic.clone(), |t| t.id.clone());
        // Only what differs from the original is saved, so later versions of
        // it still get through.
        let diff = |new: &str, old: &str| (new.trim() != old).then(|| new.trim().to_string());
        self.patch(&r, |p| {
            p.title = diff(&d.title, &s.title).filter(|t| !t.is_empty());
            p.description = diff(&d.description, s.description.as_deref().unwrap_or(""));
            p.section = diff(&d.section, was.section.as_deref().unwrap_or("")).map(|t| lang::source(&t));
            p.page = diff(&d.page, &was.page)
                .filter(|t| !t.is_empty())
                .map(|t| lang::source(&t));
            p.topic = diff(&topic, &was.topic);
            p.advanced = (d.advanced != s.advanced).then_some(d.advanced);
            p.hidden = (d.hidden != shipped.hidden.contains(&s.id)).then_some(d.hidden);
        });
    }

    fn restore_draft(&mut self) {
        self.win.set_overlay("".into());
        if let Some(r) = self.drafting.take() {
            self.patch(&r, |p| *p = Default::default());
        }
    }

    // ---- small things ----

    fn items(&self) -> impl Iterator<Item = &Ref> {
        self.lines.iter().filter_map(|l| match l {
            Line::Item(i) => Some(&i.at),
            _ => None,
        })
    }

    fn item(&self, i: i32) -> Option<Ref> {
        match self.lines.get(i as usize)? {
            Line::Item(i) => Some(i.at.clone()),
            _ => None,
        }
    }

    fn title(&self, r: &Ref) -> String {
        self.snap.setting(r).map(|(_, s)| s.title.clone()).unwrap_or_default()
    }

    fn parent(&self, r: &Ref) -> Option<Ref> {
        let (_, s) = self.snap.setting(r).ok()?;
        Some(Ref::new(&r.app, s.depends.as_ref()?))
    }

    /// Unknown counts as on, so nothing flashes as disabled while loading.
    fn is_on(&self, r: &Ref) -> bool {
        match self.values.get(r) {
            Some(Ok(v)) => v.effective().and_then(Value::as_bool).unwrap_or(true),
            _ => true,
        }
    }

    fn place_of(&self, r: &Ref) -> String {
        let Some((t, p)) = self.snap.nav.locate(r) else {
            return String::new();
        };
        let topic = &self.snap.nav.topics[t];
        match topic.pages.len() {
            1 => topic.title.clone(),
            _ => format!("{} › {}", topic.title, topic.pages[p].title),
        }
    }

    /// A value the way its control shows it. None if it's too long to help.
    fn describe(&self, r: &Ref, s: &Setting, v: &Value) -> Option<String> {
        let t = match (s.kind, v) {
            (Kind::Bool, Value::Bool(b)) => {
                if *b {
                    tr!("activado")
                } else {
                    tr!("desactivado")
                }
            }
            (Kind::Keys, _) => plain(v).replace(dial_core::keys::BETWEEN, ", "),
            (Kind::Enum, _) => {
                find_option(&options_of_known(self, r, s), v).map_or_else(|| plain(v), |o| o.label.clone())
            }
            (Kind::Font, _) => plain(v).split(',').take(2).collect::<Vec<_>>().join(" "),
            (Kind::Int | Kind::Float, _) => match &s.unit {
                Some(u) => format!("{} {u}", plain(v)),
                None => plain(v),
            },
            _ => plain(v),
        };
        Some(match t.trim() {
            "" => tr!("vacío"),
            t => t.to_string(),
        })
        .filter(|t| t.chars().count() <= 40)
    }

    fn say(&mut self, text: &str, bad: bool, undo: bool) {
        self.win.set_message(text.into());
        self.win.set_message_bad(bad);
        self.win.set_message_undo(undo);
        // Errors take longer to read.
        let time = Duration::from_secs(if bad { 8 } else { 3 });
        self.toast
            .start(TimerMode::SingleShot, time, || with(|u| u.win.set_message("".into())));
    }

    fn copy(&mut self, text: String) {
        match crate::add::copy(&text) {
            Ok(()) => {}
            Err(e) => self.say(&tr!("No se pudo copiar: {}", e), true, false),
        }
    }
}

fn options_of_known(u: &Ui, r: &Ref, s: &Setting) -> Vec<EnumOption> {
    match s.options_from {
        Some(_) => u.options_for(r, s),
        None => options_of(s),
    }
}

fn reading_default(v: Option<&Result<Reading, String>>) -> Option<Value> {
    v?.as_ref().ok()?.fallback.clone()
}

fn single(at: Ref, hidden: bool, context: bool) -> Item {
    Item {
        at,
        depth: 0,
        children: 0,
        expanded: false,
        first: false,
        last: false,
        hidden,
        context,
    }
}

fn push_block(out: &mut Vec<Line>, title: Option<String>, mut block: Vec<Item>) {
    let Some(last) = block.len().checked_sub(1) else {
        return;
    };
    block[0].first = true;
    block[last].last = true;
    out.extend(title.map(Line::Heading));
    out.extend(block.into_iter().map(Line::Item));
}

fn color(t: &str) -> Option<Color> {
    let [r, g, b] = theme::parse(t)?.map(|x| (x * 255.0).round() as u8);
    Some(Color::from_rgb_u8(r, g, b))
}

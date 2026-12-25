//! What the visual editors show and what each gesture on them changes. They
//! write through the same path as every other control.

use std::collections::HashSet;

use dial_core::backend::screens::{self, Screen};
use dial_core::descriptor::OptionsFrom;
use dial_core::keys;
use slint::platform::Key;

use super::*;
use crate::previews::{self, Look};
use crate::{Cell, Tile};

/// The ones that Plasma's own page offers.
const ACCENTS: [&str; 10] = [
    "#e93a9a", "#e93d58", "#e9643a", "#e8cb2d", "#3dd425", "#00d3b8", "#3daee9", "#b875dc", "#926ee4", "#686b6f",
];

/// Name in kwinrc, place on the map and KWin's number of each edge.
const EDGES: [(&str, f32, f32, &str); 8] = [
    ("TopLeft", -1.0, -1.0, "7"),
    ("Top", 0.0, -1.0, "0"),
    ("TopRight", 1.0, -1.0, "1"),
    ("Right", 1.0, 0.0, "2"),
    ("BottomRight", 1.0, 1.0, "3"),
    ("Bottom", 0.0, 1.0, "4"),
    ("BottomLeft", -1.0, 1.0, "5"),
    ("Left", -1.0, 0.0, "6"),
];
const NO_EDGE: &str = "9";

/// Enough for two lines on the widest page.
const FEW: usize = 12;

#[derive(Default)]
pub(super) struct Views {
    tiles: HashMap<Ref, ModelRc<Tile>>,
    cells: HashMap<Ref, ModelRc<Cell>>,
    /// Galleries showing everything.
    open: HashSet<Ref>,
    /// Asked for (None) or ready.
    looks: HashMap<(String, String), Option<Rc<Seen>>>,
    /// Screens being moved, not applied yet.
    screens: Option<Vec<Screen>>,
    dropped: f32,
    /// The shortcut being changed and the keys that somebody else has.
    capture: Option<(Ref, Option<i32>)>,
}

enum Seen {
    Picture(slint::Image),
    Scheme([Color; 5]),
    Nothing,
}

/// Changes a model in place, so what is on screen keeps its focus.
fn sync<T: Clone + PartialEq + 'static>(model: &ModelRc<T>, new: Vec<T>) {
    let Some(m) = model.as_any().downcast_ref::<VecModel<T>>() else {
        return;
    };
    while m.row_count() > new.len() {
        m.remove(m.row_count() - 1);
    }
    for (i, x) in new.into_iter().enumerate() {
        match m.row_data(i) {
            Some(old) if old == x => {}
            Some(_) => m.set_row_data(i, x),
            None => m.push(x),
        }
    }
}

fn empty<T: Clone + 'static>() -> ModelRc<T> {
    ModelRc::new(VecModel::default())
}

fn list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().map(plain).collect(),
        Some(Value::String(t)) => dial_core::value::split_list(t),
        _ => Vec::new(),
    }
}

fn button_name(k: char) -> String {
    match k {
        'M' => tr!("Icono de la aplicación"),
        'N' => tr!("Menú de la aplicación"),
        'S' => tr!("En todos los escritorios"),
        'H' => tr!("Ayuda"),
        'I' => tr!("Minimizar"),
        'A' => tr!("Maximizar"),
        'X' => tr!("Cerrar"),
        'F' => tr!("Mantener encima"),
        'B' => tr!("Mantener debajo"),
        'E' => tr!("Ocultar en capturas"),
        'L' => tr!("Enrollar"),
        '_' => tr!("Espacio"),
        k => k.to_string(),
    }
}

impl Ui {
    /// Settings on this page that a visual editor already shows.
    pub(super) fn absorbed(&self, page: &dial_core::nav::Page) -> HashSet<Ref> {
        let mut out = HashSet::new();
        for it in page.items() {
            if let Ok((_, s)) = self.snap.setting(&it.at)
                && s.view.is_some()
                && s.lock.is_none()
            {
                out.extend(s.with.iter().filter_map(|w| Ref::parse(w)));
            }
        }
        out
    }

    /// What else must be read to draw it.
    pub(super) fn companions(&self, r: &Ref) -> Vec<Ref> {
        let Ok((_, s)) = self.snap.setting(r) else {
            return Vec::new();
        };
        let with = s.with.iter().filter_map(|w| Ref::parse(w));
        with.filter(|w| self.snap.setting(w).is_ok()).collect()
    }

    fn now(&self, r: &Ref) -> Option<&Value> {
        self.values.get(r)?.as_ref().ok()?.effective()
    }

    pub(super) fn modified(&self, r: &Ref) -> bool {
        self.values
            .get(r)
            .is_some_and(|v| v.as_ref().is_ok_and(Reading::modified))
    }

    /// The other setting of a view whose id ends like this.
    fn other(&self, r: &Ref, end: &str) -> Option<Ref> {
        self.companions(r).into_iter().find(|w| w.setting.ends_with(end))
    }

    /// Turns a row into its visual editor, when there is one and everything
    /// it needs is known. Otherwise the plain control stays.
    pub(super) fn view(&mut self, row: &mut Row, at: &Ref, s: &Setting, value: &Value) {
        let done = match s.view.as_deref() {
            Some("gallery") => self.gallery(row, at, s, value),
            Some("swatches") => self.swatches(row, at, value),
            Some("titlebar") => self.titlebar(row, at, value),
            Some("edges") => self.edges(row, at),
            Some("screens") => self.screens(row, at, value),
            Some("desktops") => self.desktops(row, at, value),
            Some("layouts") => self.layouts(row, at, value),
            _ => return,
        };
        if done.is_some() {
            row.view = s.view.as_deref().unwrap_or("").into();
            row.modified |= self.companions(at).iter().any(|r| self.modified(r));
        }
    }

    fn put_cells(&mut self, row: &mut Row, at: &Ref, cells: Vec<Cell>) {
        let m = self.views.cells.entry(at.clone()).or_insert_with(empty);
        sync(m, cells);
        row.cells = m.clone();
    }

    // ---- galleries ----

    fn gallery(&mut self, row: &mut Row, at: &Ref, s: &Setting, value: &Value) -> Option<()> {
        let Some(OptionsFrom::Builtin(from)) = &s.options_from else {
            return None;
        };
        let mut all = self.options_for(at, s);
        let mut current = find_option(&all, value).map(|o| o.value.clone());
        let path = plain(value);
        if s.kind == Kind::Path && current.is_none() && path.starts_with('/') {
            let own = EnumOption {
                value: value.clone(),
                label: tr!("La de ahora"),
            };
            all.insert(0, own);
            current = Some(value.clone());
        }
        if all.is_empty() {
            return None;
        }
        let open = self.views.open.contains(at);
        let mut order: Vec<usize> = (0..all.len()).collect();
        if !open {
            // The one in use is always in sight.
            if let Some(i) = all.iter().position(|o| Some(&o.value) == current.as_ref())
                && i >= FEW / 2
            {
                order.remove(i);
                order.insert(0, i);
            }
            order.truncate(FEW);
        }
        let style = previews::style(from);
        let mut tiles = Vec::with_capacity(order.len());
        for i in &order {
            let o = &all[*i];
            let id = plain(&o.value);
            let mut t = Tile {
                label: o.label.as_str().into(),
                look: style.into(),
                index: *i as i32,
                current: Some(&o.value) == current.as_ref(),
                ..Default::default()
            };
            match self.look(from, &id).as_deref() {
                Some(Seen::Picture(p)) => {
                    (t.picture, t.ready) = (p.clone(), true);
                    if style == "scheme" {
                        t.look = "image".into();
                    }
                }
                Some(Seen::Scheme(c)) => {
                    [t.window, t.view, t.ink, t.accent, t.header] = *c;
                    t.look = "scheme".into();
                }
                Some(Seen::Nothing) if style == "scheme" => t.look = "image".into(),
                _ => {}
            }
            tiles.push(t);
        }
        row.more = (all.len() - order.len()) as i32;
        row.expanded = open;
        let m = self.views.tiles.entry(at.clone()).or_insert_with(empty);
        sync(m, tiles);
        row.tiles = m.clone();
        Some(())
    }

    /// The picture of a value; asked for the first time it's needed.
    fn look(&mut self, from: &str, id: &str) -> Option<Rc<Seen>> {
        let key = (from.to_string(), id.to_string());
        if let Some(l) = self.views.looks.get(&key) {
            return l.clone();
        }
        self.views.looks.insert(key.clone(), None);
        previews::ask(from, id, move |l| {
            let _ = slint::invoke_from_event_loop(move || {
                with(move |u| {
                    let seen = match l {
                        Look::Picture(b) => Seen::Picture(slint::Image::from_rgba8(b)),
                        Look::Scheme(c) => Seen::Scheme(c),
                        Look::Nothing => Seen::Nothing,
                    };
                    u.views.looks.insert(key, Some(Rc::new(seen)));
                    u.refresh_soon();
                })
            });
        });
        None
    }

    /// Many pictures arrive together: draws them in one go.
    fn refresh_soon(&mut self) {
        if !self.soon.running() {
            self.soon.start(TimerMode::SingleShot, Duration::from_millis(30), || {
                with(|u| u.refresh())
            });
        }
    }

    // ---- accent ----

    fn swatches(&mut self, row: &mut Row, at: &Ref, value: &Value) -> Option<()> {
        let now = color(&plain(value));
        let mut cells: Vec<Cell> = ACCENTS
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let c = color(c).unwrap_or_default();
                Cell {
                    index: i as i32,
                    label: ACCENTS[i].into(),
                    tint: c,
                    on: now == Some(c),
                    ..Default::default()
                }
            })
            .collect();
        let own = now.filter(|_| !cells.iter().any(|c| c.on));
        cells.push(Cell {
            index: ACCENTS.len() as i32,
            label: tr!("Otro color").into(),
            kind: "own".into(),
            tint: own.unwrap_or_default(),
            on: own.is_some(),
            ..Default::default()
        });
        self.put_cells(row, at, cells);
        Some(())
    }

    // ---- title bar ----

    /// Left, right and the ones not in use.
    fn buttons(&self, at: &Ref) -> Option<[Vec<char>; 3]> {
        let right = self.other(at, "ButtonsOnRight")?;
        let l: Vec<char> = plain(self.now(at)?).chars().collect();
        let r: Vec<char> = plain(self.now(&right)?).chars().collect();
        let mut all = vec!['M', 'N', 'S', 'F', 'B', 'H', 'I', 'A', 'X'];
        // Newer than the oldest Plasma 6.
        let capture = Ref::new(&at.app, "org.kde.kdecoration2.AlwaysShowExcludeFromCapture");
        if self.snap.setting(&capture).is_ok() {
            all.push('E');
        }
        all.retain(|b| !l.contains(b) && !r.contains(b));
        all.push('_');
        Some([l, r, all])
    }

    fn titlebar(&mut self, row: &mut Row, at: &Ref, _: &Value) -> Option<()> {
        let groups = self.buttons(at)?;
        let mut cells = Vec::new();
        for (g, zone) in groups.iter().zip(["l", "r", "t"]) {
            cells.extend(
                g.iter()
                    .enumerate()
                    .map(|(i, b)| Cell {
                        kind: b.to_string().into(),
                        label: button_name(*b).into(),
                        detail: zone.into(),
                        x: i as f32,
                        index: cells.len() as i32 + i as i32,
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            );
        }
        (row.wide, row.tall) = (groups[0].len() as f32, groups[1].len() as f32);
        row.index = 1;
        self.put_cells(row, at, cells);
        Some(())
    }

    /// `to`: 0… place on the left, 100… on the right, 200 out of the bar.
    fn move_button(&mut self, at: &Ref, from: usize, to: usize) {
        let (Some(mut g), Some(right)) = (self.buttons(at), self.other(at, "ButtonsOnRight")) else {
            return;
        };
        let mut i = from;
        let mut zone = 0;
        while zone < 3 && i >= g[zone].len() {
            i -= g[zone].len();
            zone += 1;
        }
        if zone > 2 || (zone == 2 && to >= 200) {
            return;
        }
        let b = g[zone].remove(i);
        if to < 200 {
            let side = to / 100;
            let mut place = to % 100;
            // It left a gap before the place where it goes.
            if side == zone && place > i {
                place -= 1;
            }
            let place = place.min(g[side].len());
            g[side].insert(place, b);
        }
        let text = |v: &[char]| Some(Value::String(v.iter().collect()));
        self.write_all(vec![(at.clone(), text(&g[0])), (right, text(&g[1]))]);
    }

    // ---- screen edges ----

    fn edge(&self, at: &Ref, i: usize) -> Ref {
        Ref::new(&at.app, format!("ElectricBorders.{}", EDGES[i].0))
    }

    /// Effects that can be tied to an edge, with the edges they have.
    fn edge_effects(&self, at: &Ref) -> Vec<(Ref, String, Vec<String>)> {
        let mut out = Vec::new();
        for r in self.companions(at) {
            let Ok((_, s)) = self.snap.setting(&r) else { continue };
            if s.kind == Kind::List && s.lock.is_none() && matches!(self.values.get(&r), Some(Ok(_))) {
                let edges = list(self.now(&r)).into_iter().filter(|e| e != NO_EDGE).collect();
                out.push((r, s.title.clone(), edges));
            }
        }
        out
    }

    fn edges(&mut self, row: &mut Row, at: &Ref) -> Option<()> {
        let effects = self.edge_effects(at);
        let mut cells = Vec::new();
        for (i, (_, x, y, number)) in EDGES.iter().enumerate() {
            let r = self.edge(at, i);
            let snap = self.snap.clone();
            let (_, s) = snap.setting(&r).ok()?;
            let v = self.now(&r).cloned().unwrap_or_else(|| "None".into());
            let effect = effects.iter().find(|e| e.2.iter().any(|n| n == number));
            let own = plain(&v) != "None" && !plain(&v).is_empty();
            let what = match effect {
                Some(e) if !own => e.1.clone(),
                _ => find_option(&s.options, &v).map_or_else(|| plain(&v), |o| o.label.clone()),
            };
            cells.push(Cell {
                label: s.title.as_str().into(),
                detail: what.into(),
                on: own || effect.is_some(),
                index: i as i32,
                x: *x,
                y: *y,
                ..Default::default()
            });
        }
        row.title = tr!("Bordes y esquinas").into();
        row.description = "".into();
        self.put_cells(row, at, cells);
        Some(())
    }

    /// What an edge can do: KWin's own actions and then the effects.
    pub(super) fn edge_choices(&self, at: &Ref, i: usize) -> (Vec<(String, String)>, Option<usize>) {
        let r = self.edge(at, i);
        let Ok((_, s)) = self.snap.setting(&r) else {
            return Default::default();
        };
        let v = self.now(&r).cloned().unwrap_or_else(|| "None".into());
        let mut out: Vec<(String, String)> = s.options.iter().map(|o| (o.label.clone(), String::new())).collect();
        let mut now = s.options.iter().position(|o| plain(&o.value) == plain(&v));
        for (n, (_, title, edges)) in self.edge_effects(at).into_iter().enumerate() {
            if plain(&v) == "None" && edges.iter().any(|e| e == EDGES[i].3) {
                now = Some(s.options.len() + n);
            }
            out.push((title, String::new()));
        }
        (out, now)
    }

    pub(super) fn choose_edge(&mut self, at: &Ref, i: usize, choice: usize) {
        let r = self.edge(at, i);
        let snap = self.snap.clone();
        let Ok((_, s)) = snap.setting(&r) else { return };
        let own = s.options.get(choice).map(|o| o.value.clone());
        let wanted = choice.checked_sub(s.options.len());
        let mut writes = vec![(r, Some(own.unwrap_or_else(|| "None".into())))];
        for (n, (r, _, mut edges)) in self.edge_effects(at).into_iter().enumerate() {
            let had = edges.iter().any(|e| e == EDGES[i].3);
            if had == (wanted == Some(n)) {
                continue;
            }
            match had {
                true => edges.retain(|e| e != EDGES[i].3),
                false => edges.push(EDGES[i].3.into()),
            }
            if edges.is_empty() {
                edges.push(NO_EDGE.into());
            }
            writes.push((r, Some(edges.into())));
        }
        self.write_all(writes);
    }

    // ---- screens ----

    fn screens(&mut self, row: &mut Row, at: &Ref, value: &Value) -> Option<()> {
        let saved = screens::parse(&plain(value))?;
        let names = |v: &[Screen]| v.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        // One was plugged in or out: what was being moved no longer counts.
        if self.views.screens.as_ref().is_some_and(|d| names(d) != names(&saved)) {
            self.views.screens = None;
        }
        let all = self.views.screens.as_ref().unwrap_or(&saved);
        row.pending = *all != saved;
        let on = || all.iter().filter(|s| s.on);
        let (x, y) = (on().map(|s| s.at.0).min()?, on().map(|s| s.at.1).min()?);
        row.wide = (on().map(|s| s.at.0 + s.size.0).max()? - x) as f32;
        row.tall = (on().map(|s| s.at.1 + s.size.1).max()? - y) as f32;
        let cells = all.iter().enumerate().map(|(i, s)| Cell {
            label: s.name.as_str().into(),
            detail: format!("{} × {}", s.size.0, s.size.1).into(),
            kind: if s.rank == 1 { "main" } else { "" }.into(),
            index: i as i32,
            on: s.on,
            x: (s.at.0 - x) as f32,
            y: (s.at.1 - y) as f32,
            w: s.size.0 as f32,
            h: s.size.1 as f32,
            ..Default::default()
        });
        let cells = cells.collect();
        self.put_cells(row, at, cells);
        Some(())
    }

    fn change_screens(&mut self, at: &Ref, f: impl FnOnce(&mut Vec<Screen>)) {
        let draft = self.views.screens.take();
        let Some(mut all) = draft.or_else(|| screens::parse(&plain(self.now(at)?))) else {
            return;
        };
        f(&mut all);
        settle(&mut all);
        self.views.screens = Some(all);
        self.refresh();
    }

    // ---- desktops ----

    fn desktops(&mut self, row: &mut Row, at: &Ref, value: &Value) -> Option<()> {
        let rows = self
            .other(at, "rows")
            .and_then(|r| self.now(&r)?.as_f64())
            .unwrap_or(1.0);
        let names = list(Some(value));
        row.tall = (rows as f32).clamp(1.0, names.len().max(1) as f32);
        let cells = names.iter().map(|n| Cell {
            label: n.as_str().into(),
            ..Default::default()
        });
        let cells = cells.collect();
        self.put_cells(row, at, cells);
        Some(())
    }

    // ---- keyboard layouts ----

    /// "es" and "es(dvorak)", with the short name of each.
    fn used_layouts(&self, at: &Ref) -> Vec<(String, String)> {
        let on = self.other(at, "Layout.Use").and_then(|r| self.now(&r)?.as_bool());
        if on != Some(true) {
            return Vec::new();
        }
        let of = |end: &str| self.other(at, end).map(|r| list(self.now(&r))).unwrap_or_default();
        let (variants, names) = (of("VariantList"), of("DisplayNames"));
        let get = |v: &[String], i: usize| v.get(i).cloned().unwrap_or_default();
        list(self.now(at))
            .into_iter()
            .enumerate()
            .map(|(i, l)| match get(&variants, i) {
                v if v.is_empty() => (l, get(&names, i)),
                v => (format!("{l}({v})"), get(&names, i)),
            })
            .collect()
    }

    fn layouts(&mut self, row: &mut Row, at: &Ref, _: &Value) -> Option<()> {
        let snap = self.snap.clone();
        let (_, s) = snap.setting(at).ok()?;
        let known = self.options_for(at, s);
        let cells = self.used_layouts(at).into_iter().map(|(id, name)| Cell {
            label: find_option(&known, &id.as_str().into())
                .map_or(id.as_str(), |o| o.label.as_str())
                .into(),
            kind: if name.is_empty() {
                id.split('(').next().unwrap_or(&id)
            } else {
                &name
            }
            .into(),
            ..Default::default()
        });
        let cells = cells.collect();
        self.put_cells(row, at, cells);
        Some(())
    }

    fn set_layouts(&mut self, at: &Ref, all: Vec<(String, String)>) {
        let split = |id: &str| match id.split_once('(') {
            Some((l, v)) => (l.to_string(), v.trim_end_matches(')').to_string()),
            None => (id.to_string(), String::new()),
        };
        let (l, v): (Vec<String>, Vec<String>) = all.iter().map(|(id, _)| split(id)).unzip();
        let names: Vec<String> = all.iter().map(|(_, n)| n.clone()).collect();
        let mut writes = vec![(at.clone(), Some(l.into()))];
        for (end, value) in [
            ("VariantList", v.into()),
            ("DisplayNames", names.into()),
            ("Layout.Use", Value::Bool(!all.is_empty())),
        ] {
            writes.extend(self.other(at, end).map(|r| (r, Some(value))));
        }
        self.write_all(writes);
    }

    pub(super) fn add_layout(&mut self, at: &Ref, id: String) {
        let mut all = self.used_layouts(at);
        if !all.iter().any(|(x, _)| *x == id) {
            all.push((id, String::new()));
            self.set_layouts(at, all);
        }
    }

    // ---- shortcuts ----

    pub(super) fn start_capture(&mut self, i: i32) {
        let Some(r) = self.item(i) else { return };
        self.win.set_picker_title(self.title(&r).into());
        self.win.set_capture_keys(empty());
        self.win.set_capture_taken("".into());
        self.win
            .set_capture_has(!self.now(&r).map(plain).unwrap_or_default().is_empty());
        self.views.capture = Some((r, None));
        self.win.set_overlay("capture".into());
        // Otherwise "Meta+E" would open the file manager instead of coming
        // here. Another process gives them back even if this one dies.
        std::thread::spawn(|| crate::cli::hold_shortcuts(true));
        let limit = Duration::from_secs(crate::cli::HOLD_SECONDS - 1);
        self.limit
            .start(TimerMode::SingleShot, limit, || with(|u| u.stop_capture()));
    }

    pub(super) fn stop_capture(&mut self) {
        if self.views.capture.take().is_some() {
            self.limit.stop();
            self.win.set_overlay("".into());
            std::thread::spawn(|| crate::cli::hold_shortcuts(false));
        }
    }

    pub(super) fn pressed(&mut self, text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) {
        let Some((r, _)) = self.views.capture.clone() else {
            return;
        };
        let Some(key) = key_name(text) else { return };
        let mut combo = String::new();
        for (on, name) in [(meta, "Meta+"), (ctrl, "Ctrl+"), (alt, "Alt+")] {
            combo += if on { name } else { "" };
        }
        // "!" already says that Shift was down.
        let symbol = key.chars().count() == 1 && !key.chars().all(char::is_alphabetic);
        if shift && !symbol {
            combo += "Shift+";
        }
        combo += &key;
        let Some(code) = keys::code(&combo) else { return };
        if combo == "Esc" {
            return self.stop_capture();
        }
        self.win.set_capture_keys(ModelRc::new(VecModel::from(chips(&combo))));
        if let Some((_, by)) = self.owner(code, &r) {
            self.views.capture = Some((r, Some(code)));
            self.win
                .set_capture_taken(tr!("Ahora lo usa «{}». Si sigues, ahí se quita.", by).into());
            return;
        }
        let plain_key = !(meta || ctrl || alt) && key.chars().count() == 1;
        if plain_key {
            self.win
                .set_capture_taken(tr!("Una tecla sola dejaría de escribir. Añade Meta, Ctrl o Alt.").into());
            self.views.capture = Some((r, None));
            return;
        }
        self.stop_capture();
        self.write(r, Some(keys::name(code).into()));
    }

    /// Who has these keys, other than `r`.
    fn owner(&self, code: i32, r: &Ref) -> Option<(Ref, String)> {
        let app = self.snap.app(&r.app).ok()?;
        app.visible().filter(|s| s.id != r.setting).find_map(|s| {
            let at = Ref::new(&r.app, &s.id);
            let has = keys::codes(&plain(self.now(&at)?))?.contains(&code);
            has.then(|| {
                let from = s.section.as_deref().unwrap_or_default();
                (at, format!("{} · {from}", s.title))
            })
        })
    }

    fn take_keys(&mut self) {
        let Some((r, Some(code))) = self.views.capture.clone() else {
            return;
        };
        let mut writes = Vec::new();
        if let Some((from, _)) = self.owner(code, &r) {
            let mut left = self.now(&from).and_then(|v| keys::codes(&plain(v))).unwrap_or_default();
            left.retain(|c| *c != code);
            writes.push((from, Some(keys::names(&left).into())));
        }
        writes.push((r, Some(keys::name(code).into())));
        self.stop_capture();
        self.write_all(writes);
    }

    // ---- gestures ----

    pub(super) fn act(&mut self, i: i32, what: &str, a: i32, b: i32) {
        match what {
            "take-keys" => return self.take_keys(),
            "clear-keys" => {
                if let Some((r, _)) = self.views.capture.clone() {
                    self.stop_capture();
                    self.write(r, Some("".into()));
                }
                return;
            }
            _ => {}
        }
        let Some(at) = self.item(i) else { return };
        let snap = self.snap.clone();
        let Ok((_, s)) = snap.setting(&at) else { return };
        let n = a.max(0) as usize;
        match (s.view.as_deref().unwrap_or(""), what) {
            ("gallery", "pick") => {
                let mut all = self.options_for(&at, s);
                let shown_first = s.kind == Kind::Path
                    && self
                        .now(&at)
                        .is_some_and(|v| plain(v).starts_with('/') && find_option(&all, v).is_none());
                if shown_first {
                    if n == 0 {
                        return;
                    }
                    all.insert(0, all[0].clone());
                }
                if let Some(o) = all.get(n)
                    && self.now(&at) != Some(&o.value)
                {
                    self.write(at, Some(o.value.clone()));
                }
            }
            ("gallery", "more" | "less") => {
                match what {
                    "more" => self.views.open.insert(at),
                    _ => self.views.open.remove(&at),
                };
                self.refresh();
            }
            ("swatches", _) => match ACCENTS.get(n) {
                Some(c) => self.write(at, Some((*c).into())),
                None => self.open_color(i),
            },
            ("titlebar", "move") => self.move_button(&at, n, b.max(0) as usize),
            ("titlebar", "add") => {
                let rights = self.buttons(&at).map_or(0, |g| g[1].len());
                self.move_button(&at, n, 100 + rights);
            }
            ("titlebar", "nudge") => {
                let Some(g) = self.buttons(&at) else { return };
                let (zone, k) = if n < g[0].len() { (0, n) } else { (1, n - g[0].len()) };
                let to = match (zone, b) {
                    (0, 1) if k + 1 == g[0].len() => 100,
                    (1, -1) if k == 0 => g[0].len(),
                    (z, 1) => z * 100 + (k + 2).min(g[z].len()),
                    (z, _) => z * 100 + k.saturating_sub(1),
                };
                self.move_button(&at, n, to);
            }
            ("edges", _) => {
                let title = self.title(&self.edge(&at, n.min(7)));
                self.pick(Picking::Edge(at, n.min(7)), &title);
            }
            ("layouts", "open") => self.pick(Picking::Layout(at), &tr!("Añadir distribución")),
            ("layouts", _) => {
                let mut all = self.used_layouts(&at);
                if n >= all.len() {
                    return;
                }
                match what {
                    "up" => all.swap(n, n.saturating_sub(1)),
                    _ => drop(all.remove(n)),
                }
                self.set_layouts(&at, all);
            }
            ("desktops", "rows") => {
                if let Some(r) = self.other(&at, "rows") {
                    self.write(r, Some(a.into()));
                }
            }
            ("desktops", _) => {
                let mut names = list(self.now(&at));
                match what {
                    "add" => names.push(tr!("Escritorio {}", names.len() + 1)),
                    _ if n < names.len() && names.len() > 1 => drop(names.remove(n)),
                    _ => return,
                }
                self.write(at, Some(names.into()));
            }
            ("screens", "place-x") => self.views.dropped = a as f32,
            ("screens", "place-y") => {
                let x = self.views.dropped as i32;
                self.change_screens(&at, |all| {
                    let corner = corner(all);
                    drop_at(all, n, (x + corner.0, b + corner.1));
                });
            }
            ("screens", "side") => self.change_screens(&at, |all| {
                let Some(o) = (0..all.len()).find(|o| *o != n && all[*o].on).map(|o| all[o].clone()) else {
                    return;
                };
                let size = all[n].size;
                all[n].at = match b {
                    0 => (o.at.0 - size.0, o.at.1),
                    1 => (o.at.0 + o.size.0, o.at.1),
                    2 => (o.at.0, o.at.1 - size.1),
                    _ => (o.at.0, o.at.1 + o.size.1),
                };
            }),
            ("screens", "main") => self.change_screens(&at, |all| {
                let old = all[n].rank;
                for s in all.iter_mut().filter(|s| s.rank == 1) {
                    s.rank = old;
                }
                all[n].rank = 1;
            }),
            ("screens", "power") => self.change_screens(&at, |all| {
                if all[n].on && all.iter().filter(|s| s.on).count() == 1 {
                    return;
                }
                let end = all
                    .iter()
                    .filter(|s| s.on)
                    .map(|s| s.at.0 + s.size.0)
                    .max()
                    .unwrap_or(0);
                let last = all.iter().map(|s| s.rank).max().unwrap_or(0);
                let s = &mut all[n];
                s.on = !s.on;
                if s.on {
                    // Its real size is only known once it's lit.
                    let size = if s.size.0 > 0 { s.size } else { (1920, 1080) };
                    (s.at, s.size, s.rank) = ((end, 0), size, last + 1);
                } else {
                    s.rank = 0;
                }
            }),
            ("screens", "apply") => {
                if let Some(all) = self.views.screens.take() {
                    self.write(at, Some(screens::text(&all).into()));
                }
            }
            ("screens", "discard") => {
                self.views.screens = None;
                self.refresh();
            }
            _ => {}
        }
    }

    pub(super) fn act_text(&mut self, i: i32, _: &str, a: i32, text: &str) {
        let Some(at) = self.item(i) else { return };
        let mut names = list(self.now(&at));
        let text = text.trim();
        if let Some(n) = names.get_mut(a.max(0) as usize)
            && !text.is_empty()
            && n != text
        {
            *n = text.into();
            self.write(at, Some(names.into()));
        }
    }
}

/// "Meta+Shift+E" and another one -> the keys to draw; "" goes in between.
pub(super) fn chips(text: &str) -> Vec<SharedString> {
    let mut out: Vec<SharedString> = Vec::new();
    for (i, one) in text.split(keys::BETWEEN).filter(|t| !t.is_empty()).enumerate() {
        if i > 0 {
            out.push("".into());
        }
        // The key itself may be "+".
        let (mods, key) = match one.strip_suffix("++") {
            Some(m) => (m, "+"),
            None => one.rsplit_once('+').filter(|(_, k)| !k.is_empty()).unwrap_or(("", one)),
        };
        out.extend(mods.split('+').filter(|m| !m.is_empty()).map(SharedString::from));
        out.push(drawn(key).into());
    }
    out
}

/// The sign on the keyboard, for the keys that have one.
fn drawn(key: &str) -> &str {
    match key {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "Return" | "Enter" => "⏎",
        k => k,
    }
}

/// The name of a pressed key; None for modifiers alone.
fn key_name(text: &str) -> Option<String> {
    let special = [
        (Key::Escape, "Esc"),
        (Key::Tab, "Tab"),
        (Key::Backtab, "Backtab"),
        (Key::Backspace, "Backspace"),
        (Key::Return, "Return"),
        (Key::Insert, "Ins"),
        (Key::Delete, "Del"),
        (Key::Pause, "Pause"),
        (Key::SysReq, "Print"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::LeftArrow, "Left"),
        (Key::UpArrow, "Up"),
        (Key::RightArrow, "Right"),
        (Key::DownArrow, "Down"),
        (Key::PageUp, "PgUp"),
        (Key::PageDown, "PgDown"),
        (Key::ScrollLock, "ScrollLock"),
        (Key::Menu, "Menu"),
        (Key::Space, "Space"),
    ];
    let functions = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
    ];
    let is = |k: &Key| SharedString::from(*k) == text;
    if let Some((_, n)) = special.iter().find(|(k, _)| is(k)) {
        return Some((*n).into());
    }
    if let Some(i) = functions.iter().position(is) {
        return Some(format!("F{}", i + 1));
    }
    let mut c = text.chars();
    let one = c.next().filter(|_| c.next().is_none())?;
    match one {
        // Ctrl+letter may arrive as its control code.
        '\u{1}'..='\u{1a}' => Some(((one as u8 - 1 + b'A') as char).to_string()),
        // The rest of Slint's special keys live here.
        '\u{e000}'..='\u{f8ff}' => None,
        c if c.is_control() => None,
        c => Some(c.to_uppercase().to_string()),
    }
}

fn corner(all: &[Screen]) -> (i32, i32) {
    let on = || all.iter().filter(|s| s.on);
    (
        on().map(|s| s.at.0).min().unwrap_or(0),
        on().map(|s| s.at.1).min().unwrap_or(0),
    )
}

/// KWin wants the arrangement to start at 0,0.
fn settle(all: &mut [Screen]) {
    let (x, y) = corner(all);
    for s in all.iter_mut().filter(|s| s.on) {
        s.at = (s.at.0 - x, s.at.1 - y);
    }
}

fn overlap(a: (i32, i32), sa: (i32, i32), b: &Screen) -> bool {
    a.0 < b.at.0 + b.size.0 && b.at.0 < a.0 + sa.0 && a.1 < b.at.1 + b.size.1 && b.at.1 < a.1 + sa.1
}

/// Puts a screen touching the nearest side of another one, lined up with it
/// when it's close: a gap would trap the pointer.
fn drop_at(all: &mut [Screen], n: usize, want: (i32, i32)) {
    let size = all[n].size;
    let others: Vec<Screen> = all
        .iter()
        .enumerate()
        .filter(|(i, s)| *i != n && s.on)
        .map(|(_, s)| s.clone())
        .collect();
    // Along the shared side: lines up starts, ends or middles.
    let along = |p: i32, len: i32, from: i32, to: i32| {
        let near = (to / 8).max(len / 8);
        let lined = [from, from + to - len, from + (to - len) / 2];
        let best = lined.into_iter().min_by_key(|l| l.abs_diff(p)).unwrap_or(from);
        match best.abs_diff(p) as i32 <= near {
            true => best,
            // At least a tenth of the side in touch.
            false => p.clamp(from - len + len / 10, from + to - len / 10),
        }
    };
    let mut best: Option<((i32, i32), i64)> = None;
    for o in &others {
        let y = along(want.1, size.1, o.at.1, o.size.1);
        let x = along(want.0, size.0, o.at.0, o.size.0);
        for at in [
            (o.at.0 + o.size.0, y),
            (o.at.0 - size.0, y),
            (x, o.at.1 + o.size.1),
            (x, o.at.1 - size.1),
        ] {
            if others.iter().any(|b| overlap(at, size, b)) {
                continue;
            }
            let (dx, dy) = ((at.0 - want.0) as i64, (at.1 - want.1) as i64);
            let far = dx * dx + dy * dy;
            if best.is_none_or(|(_, b)| far < b) {
                best = Some((at, far));
            }
        }
    }
    if let Some((at, _)) = best {
        all[n].at = at;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(name: &str, at: (i32, i32), size: (i32, i32)) -> Screen {
        Screen {
            name: name.into(),
            on: true,
            at,
            size,
            rank: 1,
        }
    }

    #[test]
    fn screens_never_overlap_nor_leave_gaps() {
        let start = vec![
            screen("A", (0, 0), (3440, 1440)),
            screen("B", (3440, 487), (1920, 1080)),
            screen("C", (0, 1440), (1280, 720)),
        ];
        for x in (-4000..8000).step_by(370) {
            for y in (-3000..4000).step_by(290) {
                let mut all = start.clone();
                drop_at(&mut all, 1, (x, y));
                settle(&mut all);
                assert_eq!(corner(&all), (0, 0));
                for (i, a) in all.iter().enumerate() {
                    assert!(
                        !all[i + 1..].iter().any(|b| overlap(a.at, a.size, b)),
                        "{x},{y}: {all:?}"
                    );
                }
                let grown = (all[1].size.0 + 2, all[1].size.1 + 2);
                let at = (all[1].at.0 - 1, all[1].at.1 - 1);
                assert!([0, 2].iter().any(|o| overlap(at, grown, &all[*o])), "{x},{y}: {all:?}");
            }
        }
    }

    #[test]
    fn close_edges_line_up() {
        let mut all = vec![screen("A", (0, 0), (1920, 1080)), screen("B", (1920, 0), (1920, 1080))];
        drop_at(&mut all, 1, (1990, 40));
        assert_eq!(all[1].at, (1920, 0));
        drop_at(&mut all, 1, (30, -1000));
        assert_eq!(all[1].at, (0, -1080));
    }

    #[test]
    fn shortcuts_are_drawn_key_by_key() {
        let t = |s: &str| chips(s).iter().map(|c| c.to_string()).collect::<Vec<_>>().join("|");
        assert_eq!(t("Meta+Shift+E"), "Meta|Shift|E");
        assert_eq!(t("Meta++\tF5"), "Meta|+||F5");
        assert_eq!(t("+"), "+");
        assert_eq!(t(""), "");
    }
}

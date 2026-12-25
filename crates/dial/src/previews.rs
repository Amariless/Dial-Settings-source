//! Small pictures of themes, icons, cursors and wallpapers, made on two
//! threads so a slow disk or a huge photo never holds the window.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use dial_core::backend::kconfig;
use dial_core::fsutil::expand;
use dial_core::options::{data_dirs, ini_name};
use resvg::{tiny_skia, usvg};
use slint::{Color, Rgba8Pixel, SharedPixelBuffer};
use tiny_skia::{Pixmap, Transform};

pub enum Look {
    Picture(SharedPixelBuffer<Rgba8Pixel>),
    /// Window, list, text, accent and title bar.
    Scheme([Color; 5]),
    Nothing,
}

type Job = (String, String, Box<dyn FnOnce(Look) + Send>);

/// `list` is the name of the option list the value comes from.
pub fn ask(list: &str, value: &str, done: impl FnOnce(Look) + Send + 'static) {
    static QUEUE: OnceLock<Sender<Job>> = OnceLock::new();
    let tx = QUEUE.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let rx: Arc<Mutex<Receiver<Job>>> = rx.clone();
            std::thread::spawn(move || {
                loop {
                    let job = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok((list, value, done)) = job else { return };
                    // Files of strangers: a broken one only loses its picture.
                    let made = std::panic::catch_unwind(|| make(&list, &value)).ok().flatten();
                    done(made.unwrap_or(Look::Nothing));
                }
            });
        }
        tx
    });
    let _ = tx.send((list.into(), value.into(), Box::new(done)));
}

/// How each list is drawn: image, scheme or strip.
pub fn style(list: &str) -> &'static str {
    match list {
        "color-schemes" | "plasma-themes" | "dial-themes" | "window-frames" => "scheme",
        "icon-themes" | "cursor-themes" => "strip",
        _ => "image",
    }
}

fn make(list: &str, value: &str) -> Option<Look> {
    let package = |sub: &str| find_dir(&format!("{sub}/{value}"));
    match list {
        "wallpapers" => {
            let p = expand(value);
            let file = if p.is_dir() { packaged(&p)? } else { p };
            picture(&file)
        }
        "global-themes" => {
            let dir = package("plasma/look-and-feel")?.join("contents/previews");
            first_picture(
                &dir,
                &[
                    "preview.png",
                    "preview.jpg",
                    "fullscreenpreview.jpg",
                    "fullscreenpreview.png",
                ],
            )
        }
        "splash-screens" => {
            let dir = package("plasma/look-and-feel")?.join("contents/previews");
            first_picture(&dir, &["splash.png", "splash.jpg"])
        }
        "color-schemes" => {
            let file = find_file(&format!("color-schemes/{value}.colors"))?;
            scheme(&std::fs::read_to_string(file).ok()?)
        }
        "plasma-themes" => {
            let own = package("plasma/desktoptheme").map(|d| d.join("colors"));
            let text = own.and_then(|f| std::fs::read_to_string(f).ok());
            // Without colors of its own it follows the system's.
            scheme(&text.or_else(|| std::fs::read_to_string(expand("$XDG_CONFIG_HOME/kdeglobals")).ok())?)
        }
        "dial-themes" => Some(Look::Scheme(crate::theme::sample(value)?)),
        "icon-themes" => icons(value),
        "cursor-themes" => cursors(value),
        "window-frames" => frame(value),
        _ => None,
    }
}

fn find_dir(sub: &str) -> Option<PathBuf> {
    data_dirs().into_iter().map(|d| d.join(sub)).find(|p| p.is_dir())
}

fn find_file(sub: &str) -> Option<PathBuf> {
    data_dirs().into_iter().map(|d| d.join(sub)).find(|p| p.is_file())
}

fn first_picture(dir: &Path, names: &[&str]) -> Option<Look> {
    names
        .iter()
        .map(|n| dir.join(n))
        .filter(|p| p.exists())
        .find_map(|p| picture(&p))
}

/// The smallest picture of a wallpaper package that is still big enough.
fn packaged(dir: &Path) -> Option<PathBuf> {
    let shot = dir.join("contents/screenshot.png");
    if shot.exists() {
        return Some(shot);
    }
    let width = |p: &PathBuf| {
        let name = p.file_stem()?.to_str()?;
        name.split_once('x')?.0.parse::<u32>().ok()
    };
    let all: Vec<PathBuf> = std::fs::read_dir(dir.join("contents/images"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    let fitting = all
        .iter()
        .filter(|p| width(p).is_some_and(|w| w >= 400))
        .min_by_key(|p| width(p));
    fitting.or(all.first()).cloned()
}

fn picture(file: &Path) -> Option<Look> {
    if file.metadata().ok()?.len() > 80 << 20 {
        return None;
    }
    let img = image::ImageReader::open(file)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let small = img.thumbnail(420, 280).into_rgba8();
    Some(Look::Picture(SharedPixelBuffer::clone_from_slice(
        small.as_raw(),
        small.width(),
        small.height(),
    )))
}

fn from_pixmap(p: Pixmap) -> Look {
    let (w, h) = (p.width(), p.height());
    Look::Picture(SharedPixelBuffer::clone_from_slice(&p.take_demultiplied(), w, h))
}

fn color(doc: &kconfig::KDoc, group: &str, key: &str) -> Option<Color> {
    let [r, g, b] = crate::theme::parse(doc.get(&[group.to_string()], key)?)?.map(|x| (x * 255.0).round() as u8);
    Some(Color::from_rgb_u8(r, g, b))
}

fn scheme(text: &str) -> Option<Look> {
    let doc = kconfig::parse(text);
    let window = color(&doc, "Colors:Window", "BackgroundNormal")?;
    Some(Look::Scheme([
        window,
        color(&doc, "Colors:View", "BackgroundNormal").unwrap_or(window),
        color(&doc, "Colors:Window", "ForegroundNormal")?,
        color(&doc, "Colors:Selection", "BackgroundNormal")
            .or_else(|| color(&doc, "Colors:View", "DecorationFocus"))
            .unwrap_or(Color::from_rgb_u8(61, 174, 233)),
        color(&doc, "Colors:Header", "BackgroundNormal")
            .or_else(|| color(&doc, "WM", "activeBackground"))
            .unwrap_or(window),
    ]))
}

// ---- icons ----

/// A file of an icon theme or of the ones it builds on.
pub fn icon(theme: &str, name: &str) -> Option<PathBuf> {
    const SIZES: [&str; 6] = ["48", "64", "32", "scalable", "24", "22"];
    const KINDS: [&str; 8] = [
        "places",
        "apps",
        "preferences",
        "devices",
        "categories",
        "mimetypes",
        "actions",
        "status",
    ];
    let mut dirs: Vec<PathBuf> = data_dirs().into_iter().map(|d| d.join("icons")).collect();
    dirs.insert(0, expand("~/.icons"));
    let mut chain = vec![theme.to_string()];
    let mut i = 0;
    while i < chain.len() && i < 8 {
        for base in dirs.iter().map(|d| d.join(&chain[i])).filter(|b| b.is_dir()) {
            for (size, kind) in SIZES.iter().flat_map(|s| KINDS.iter().map(move |k| (s, k))) {
                for sub in [
                    format!("{kind}/{size}"),
                    format!("{size}x{size}/{kind}"),
                    format!("{size}/{kind}"),
                ] {
                    let found = ["svg", "png"]
                        .iter()
                        .map(|x| base.join(&sub).join(format!("{name}.{x}")));
                    if let Some(p) = found.into_iter().find(|p| p.exists()) {
                        return Some(p);
                    }
                }
            }
        }
        let index = dirs
            .iter()
            .find_map(|d| std::fs::read_to_string(d.join(&chain[i]).join("index.theme")).ok());
        let parents = index
            .and_then(|t| ini_name(&t, "[Icon Theme]", "Inherits"))
            .unwrap_or_default();
        for p in parents.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if !chain.iter().any(|c| c == p) {
                chain.push(p.into());
            }
        }
        i += 1;
    }
    None
}

fn icons(theme: &str) -> Option<Look> {
    const SHOW: [&[&str]; 4] = [
        &["folder"],
        &["text-x-generic", "text-plain"],
        &["preferences-system", "systemsettings", "configure"],
        &["utilities-terminal", "terminal", "user-trash"],
    ];
    const SIDE: u32 = 72;
    let mut out = Pixmap::new(SIDE * 4 + 36, SIDE)?;
    let mut x = 0;
    for one in SHOW
        .iter()
        .filter_map(|names| drawn(&names.iter().find_map(|n| icon(theme, n))?, SIDE))
    {
        out.draw_pixmap(x, 0, one.as_ref(), &Default::default(), Transform::identity(), None);
        x += SIDE as i32 + 12;
    }
    (x > 0).then(|| from_pixmap(out))
}

fn drawn(file: &Path, side: u32) -> Option<Pixmap> {
    if file.extension().is_some_and(|x| x == "png") {
        let img = image::open(file).ok()?;
        let img = img
            .resize(side, side, image::imageops::FilterType::Triangle)
            .into_rgba8();
        let (w, h) = img.dimensions();
        return premultiplied(img.into_raw(), w, h);
    }
    let tree = svg(file)?;
    let mut p = Pixmap::new(side, side)?;
    let k = side as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, Transform::from_scale(k, k), &mut p.as_mut());
    Some(p)
}

fn premultiplied(mut px: Vec<u8>, w: u32, h: u32) -> Option<Pixmap> {
    for c in px.chunks_exact_mut(4) {
        let a = c[3] as u16;
        for x in &mut c[..3] {
            *x = (*x as u16 * a / 255) as u8;
        }
    }
    Pixmap::from_vec(px, tiny_skia::IntSize::from_wh(w, h)?)
}

fn svg(file: &Path) -> Option<usvg::Tree> {
    usvg::Tree::from_data(&std::fs::read(file).ok()?, &usvg::Options::default()).ok()
}

// ---- cursors ----

fn cursors(theme: &str) -> Option<Look> {
    const SHOW: [&[&str]; 4] = [
        &["left_ptr", "default", "arrow"],
        &["pointer", "hand2", "pointing_hand", "hand1"],
        &["wait", "watch", "progress"],
        &["text", "xterm", "ibeam"],
    ];
    const SIDE: u32 = 56;
    let mut dirs: Vec<PathBuf> = data_dirs().into_iter().map(|d| d.join("icons")).collect();
    dirs.insert(0, expand("~/.icons"));
    let dir = dirs
        .iter()
        .map(|d| d.join(theme).join("cursors"))
        .find(|d| d.is_dir())?;
    let mut out = Pixmap::new(SIDE * 4 + 60, SIDE)?;
    let mut any = false;
    for (i, names) in SHOW.iter().enumerate() {
        let found = names.iter().find_map(|n| std::fs::read(dir.join(n)).ok());
        let Some(one) = found.and_then(|b| cursor(&b)) else {
            continue;
        };
        let k = (SIDE as f32 / one.width().max(one.height()) as f32).min(1.5);
        let (x, y) = (
            i as f32 * (SIDE as f32 + 20.0) + (SIDE as f32 - one.width() as f32 * k) / 2.0,
            (SIDE as f32 - one.height() as f32 * k) / 2.0,
        );
        let paint = tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        out.draw_pixmap(
            0,
            0,
            one.as_ref(),
            &paint,
            Transform::from_row(k, 0.0, 0.0, k, x, y),
            None,
        );
        any = true;
    }
    any.then(|| from_pixmap(out))
}

/// The first frame of an Xcursor file, in the size closest to 48.
fn cursor(b: &[u8]) -> Option<Pixmap> {
    let n = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    if b.get(..4)? != b"Xcur" {
        return None;
    }
    let (start, count) = (n(4)? as usize, n(12)?.min(4096) as usize);
    let entries = (0..count).filter_map(|i| {
        let at = start + i * 12;
        (n(at)? == 0xfffd_0002).then_some((n(at + 4)?, n(at + 8)? as usize))
    });
    let (_, at) = entries.min_by_key(|(size, _)| size.abs_diff(48))?;
    let (w, h) = (n(at + 16)?, n(at + 20)?);
    if !(1..=512).contains(&w) || !(1..=512).contains(&h) {
        return None;
    }
    let from = at + n(at)? as usize;
    let mut px = b.get(from..from + (w * h * 4) as usize)?.to_vec();
    // Blue first in the file; already multiplied by the alpha.
    px.chunks_exact_mut(4).for_each(|c| {
        c.swap(0, 2);
        let a = c[3];
        c[..3].iter_mut().for_each(|x| *x = (*x).min(a));
    });
    Pixmap::from_vec(px, tiny_skia::IntSize::from_wh(w, h)?)
}

// ---- window frames ----

/// Aurorae themes are drawings with a table of measures: this puts together
/// the top of a window with them. The other frames are programs, and take
/// the colors of the system.
fn frame(value: &str) -> Option<Look> {
    let system = || scheme(&std::fs::read_to_string(expand("$XDG_CONFIG_HOME/kdeglobals")).ok()?);
    let Some(name) = value.strip_prefix("__aurorae__svg__") else {
        return system();
    };
    let dir = find_dir(&format!("aurorae/themes/{name}"))?;
    let read = |f: &str| ["svg", "svgz"].iter().find_map(|x| svg(&dir.join(format!("{f}.{x}"))));
    let rc = kconfig::parse(&std::fs::read_to_string(dir.join(format!("{name}rc"))).unwrap_or_default());
    let layout = ["Layout".to_string()];
    let size = |k: &str, or: f32| rc.get(&layout, k).and_then(|v| v.trim().parse().ok()).unwrap_or(or);
    let deco = read("decoration")?;

    // Everything in the theme's own pixels, enlarged at the end.
    const K: f32 = 1.5;
    const MARGIN: f32 = 14.0;
    let (w, h) = (240.0f32, 139.0f32);
    let mut out = Pixmap::new((w * K) as u32, (h * K) as u32)?;
    let put = |out: &mut Pixmap, tree: &usvg::Tree, id: &str, at: [f32; 4]| -> Option<()> {
        let node = tree.node_by_id(id)?;
        let own = node.abs_layer_bounding_box()?;
        let t = Transform::from_row(
            at[2] / own.width() * K,
            0.0,
            0.0,
            at[3] / own.height() * K,
            at[0] * K,
            at[1] * K,
        );
        // resvg leaves out the transform of whatever holds the piece.
        let outer = match node {
            usvg::Node::Group(g) => node.abs_transform().pre_concat(g.transform().invert()?),
            _ => node.abs_transform(),
        };
        let t = t
            .pre_translate(-own.x(), -own.y())
            .pre_concat(outer)
            .pre_translate(own.x(), own.y());
        resvg::render_node(node, t, &mut out.as_mut())
    };
    let natural = |id: &str| {
        let b = deco
            .node_by_id(&format!("decoration-{id}"))
            .and_then(|n| n.abs_layer_bounding_box());
        b.map_or((0.0, 0.0), |b| (b.width(), b.height()))
    };
    // The drawing also holds the shadow, outside the window.
    let (x0, x1) = (
        MARGIN - size("PaddingLeft", 0.0),
        w - MARGIN + size("PaddingRight", 0.0),
    );
    let y0 = MARGIN - size("PaddingTop", 0.0);
    let (left, right, top) = (natural("left").0, natural("right").0, natural("top").1);
    let (inner, below) = (x1 - x0 - left - right, h - y0 - top);
    for (id, at) in [
        ("topleft", [x0, y0, left, top]),
        ("top", [x0 + left, y0, inner, top]),
        ("topright", [x1 - right, y0, right, top]),
        ("left", [x0, y0 + top, left, below]),
        ("center", [x0 + left, y0 + top, inner, below]),
        ("right", [x1 - right, y0 + top, right, below]),
    ] {
        put(&mut out, &deco, &format!("decoration-{id}"), at);
    }
    let bar = size("TitleHeight", 20.0);
    // What a program would paint inside.
    if let Some(Look::Scheme([_, view, ..])) = system() {
        let (x, y) = (
            MARGIN + size("BorderLeft", 5.0),
            MARGIN + size("TitleEdgeTop", 5.0) + bar + size("TitleEdgeBottom", 5.0),
        );
        let inside = tiny_skia::Rect::from_ltrb(x, y, w - MARGIN - size("BorderRight", 5.0), h)?;
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(view.red(), view.green(), view.blue(), 255);
        out.fill_rect(inside, &paint, Transform::from_scale(K, K), None);
    }
    let (bw, bh) = (
        size("ButtonWidth", 20.0),
        size("ButtonHeight", size("ButtonWidth", 20.0)),
    );
    let y = MARGIN + size("TitleEdgeTop", 5.0) + size("ButtonMarginTop", 0.0) + (bar - bh).max(0.0) / 2.0;
    let mut x = w - MARGIN - size("TitleEdgeRight", 5.0);
    for b in ["close", "maximize", "minimize"] {
        let Some(tree) = read(b) else { continue };
        x -= bw;
        put(&mut out, &tree, "active-center", [x, y, bw, bh]);
        x -= size("ButtonSpacing", 5.0);
    }
    Some(from_pixmap(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// To look at them: DIAL_PICTURES=folder cargo test pictures -- --ignored
    #[test]
    #[ignore]
    fn pictures_of_this_machine() {
        let to = PathBuf::from(std::env::var("DIAL_PICTURES").unwrap());
        for list in [
            "window-frames",
            "plasma-themes",
            "splash-screens",
            "icon-themes",
            "cursor-themes",
        ] {
            let from = dial_core::descriptor::OptionsFrom::Builtin(list.into());
            for o in dial_core::options::resolve(&from).unwrap() {
                let id = dial_core::value::plain(&o.value);
                match make(list, &id) {
                    Some(Look::Picture(b)) => {
                        let at = to.join(format!("{list}-{id}.png"));
                        image::save_buffer(at, b.as_bytes(), b.width(), b.height(), image::ColorType::Rgba8).unwrap();
                    }
                    Some(Look::Scheme(_)) => println!("{list} {id}: colors"),
                    _ => println!("{list} {id}: nothing"),
                }
            }
        }
    }
}

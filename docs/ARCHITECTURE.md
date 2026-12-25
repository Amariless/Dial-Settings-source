# Architecture

```
crates/dial-core    finds, reads, writes and organizes settings; no UI
crates/dial         the window (Slint) and the command line
data/               everything that is content, not code
```

The rule behind most decisions: **if it describes a setting, a place or a
look, it is data.** Titles, descriptions, groups, pages, themes and icons are
files in `data/`, embedded in the binary and replaceable by the user.

## From the system to the screen

1. **Providers** (`dial-core/src/provider`) look at the machine and return
   `Descriptor`s: KDE schemas, KWin effects and scripts, GSettings, devices,
   services, Caelestia, KCMs, and unknown files in `~/.config`. Descriptors
   shipped in `data/descriptors` or written by the user are the same type.
2. Exact duplicates (same file, group and key) are dropped; the provider that
   knows the setting best runs first.
3. Two **overlays** are applied: `data/curated` (our titles, descriptions and
   placement), then the user's. They only hold differences, so a new version
   of a program or of Dial never overwrites an edit.
4. `nav.rs` sorts the result into topics, pages and sections. A setting that
   `depends` on another one goes right below it.
5. The outcome is an immutable `Snapshot`, shared by every thread.

The raw result of step 1 is cached (`~/.cache/dial/catalog.json`). The window
opens from the cache and a full scan runs on the side; the catalog is replaced
only if something changed.

## Reading and writing

A `Source` says where a value lives and its `Format`. Each format has a module
in `backend/`, and `value.rs` converts between stored text and typed values.

`Engine::write` validates, saves a copy of the file, writes (atomically, or
through the program that owns the setting), reads back, and records the change
in the journal. If what it reads isn't what it wrote, the write failed. A
program that fails after changing the value still leaves an entry, so it can
be undone. KDE files are written with `kwriteconfig6 --notify` so running programs notice.

Commands are argument lists, never shell text, with a time limit. Resetting a
setting that a command writes runs its `unset`, or writes the default.

`Engine::write_all` makes several changes one step of undo. That is how the
views below move a button from one side to the other.

Settings with `confirm` go back by themselves after 15 seconds unless the user
says yes, also if the window is closed in the meantime.

What needs the administrator is shown and changed in KDE: Dial has no part that
runs as root.

## Threads

`Service` owns the engine on its own thread; the window sends `Request`s and
receives `Event`s. Reads run on short-lived threads: files answer first,
commands later. The UI thread never touches a disk or waits for a program.

Config files are watched, so changes made elsewhere show up at once.

## Languages

Texts are written in Spanish, in the code and in `data/`;
`data/i18n/<lang>.json` maps each one to its translation. `tr!` and `lang::t`
look them up, and `build.rs` turns the same files into what Slint reads.
`tools/textos.py` says what each language lacks and fails if something does.
Names that KDE already translates come from KDE.

What is saved to disk is always the Spanish text, so changing the language
loses nothing.

## The window

`ui.rs` keeps what is being shown and nothing else. A list of `Line`s is
computed from the snapshot, and rows are updated in place, so the control in
use keeps its focus. A change is shown at once and settled by the read that
follows it.

```
ui/theme.slint      every color, size and shape; filled in by theme.rs
ui/model.slint      the structs and callbacks shared with Rust
ui/widgets/         icon, text, buttons, list, controls
ui/row.slint        one setting
ui/nav.slint        topics, pages, search box
ui/views.slint      the visual editors: tiles, title bar, edges, screens, keys
ui/frame.slint      Dial's own title bar and the welcome
ui/overlays.slint   option lists, colors, editor, messages
ui/app.slint        puts them together
```

Widgets don't hard-code looks. A new look is a theme file; a new structure is
a value of `Theme.nav`, `Theme.rows` or `Theme.toggle` and an `if` where it
matters.

A setting with `view = "…"` is drawn by one of the visual editors (`views.rs`),
and `with` names the other settings it takes over. Without its view it is still
a normal row, so nothing depends on them. A topic with `blocks` in `nav.toml`
gets tabs, and its pages go inside.

The window is drawn by the processor (`docs/DECISIONES.md` has the numbers).
That renderer doesn't rotate: turned shapes are drawn as paths.

Lists only build the rows in view. Slint draws on demand: nothing runs while
nothing changes.

## Common changes

| To… | Edit |
|---|---|
| fix a title or move a setting | `data/curated/*.toml` |
| reorder or rename topics and pages | `data/nav.toml` |
| add a command-based setting | `data/descriptors/*.toml` |
| add a look | `data/themes/*.toml` |
| support another project's own schema | a module in `provider/` |
| support another file format | a module in `backend/` and `Format` |
| add a language | `data/i18n/<lang>.json` and `LANGUAGES` in `lang.rs` |
| add a visual editor | `view` in `data/curated`, `views.rs`, `views.slint` |
| add a kind of control | `Kind`, `fill()` in `ui.rs`, `Control` in `row.slint` |

`dial doctor` and `tools/textos.py` after touching data, `cargo test
--workspace` after touching code. Before a release,
`packaging/pruebas/plasma-real.sh debian13 tumbleweed fedora44 ubuntu2404`
changes and undoes every setting of real Plasmas inside containers.

## Trying it without touching your settings

`DIAL_CONFIG_DIR`, `DIAL_STATE_DIR` and `DIAL_CACHE_DIR` move Dial's own
files. Set `XDG_CONFIG_HOME` to a copy to also protect everybody else's.
`packaging/pruebas/ventana-aislada.sh` opens the window in a desktop of its own
and takes pictures of it. `WAYLAND_DEBUG=1` shows when each frame is handed over.

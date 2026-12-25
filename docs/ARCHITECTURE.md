# Architecture

```
crates/dial-core    finds, reads, writes and organizes settings; no UI
crates/dial         the window (Slint) and the command line
crates/dial-helper  the only part that runs as root; no dependencies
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
in the journal. If what it reads isn't what it wrote, the write failed. KDE
files are written with `kwriteconfig6 --notify` so running programs notice.

Commands are argument lists, never shell text, with a time limit.

Settings with `confirm` go back by themselves after 15 seconds unless the user
says yes, also if the window is closed in the meantime.

### Root files

`dial-helper` is started with `pkexec`. It has a compiled list of files, keys
and accepted values and ignores everything else, so a bad descriptor can't use
it to edit something new. It only runs from a folder root owns.

## Threads

`Service` owns the engine on its own thread; the window sends `Request`s and
receives `Event`s. Reads run on short-lived threads: files answer first,
commands later. The UI thread never touches a disk or waits for a program.

Config files are watched, so changes made elsewhere show up at once.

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
ui/overlays.slint   option lists, colors, editor, messages
ui/app.slint        puts them together
```

Widgets don't hard-code looks. A new look is a theme file; a new structure is
a value of `Theme.nav`, `Theme.rows` or `Theme.toggle` and an `if` where it
matters.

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
| let the helper touch another key | `ALLOWED` in `dial-helper` |
| add a kind of control | `Kind`, `fill()` in `ui.rs`, `Control` in `row.slint` |

`dial doctor` after touching data, `cargo test --workspace` after touching
code.

## Trying it without touching your settings

`DIAL_CONFIG_DIR`, `DIAL_STATE_DIR` and `DIAL_CACHE_DIR` move Dial's own
files. Set `XDG_CONFIG_HOME` to a copy to also protect everybody else's.
`WAYLAND_DEBUG=1` shows when each frame is handed over.

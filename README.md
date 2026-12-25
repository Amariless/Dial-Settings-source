<p align="center"><img src="packaging/linux/io.github.Amariless.DialSettings.svg" width="96" alt=""></p>
<h1 align="center">Dial Settings</h1>
<p align="center">All your KDE Plasma 6 settings in one place: Plasma itself, things you normally<br>
change with commands, and projects such as the Caelestia shell.</p>

![The window frame page: a title bar whose buttons are dragged into place](docs/images/frames.webp)

| | |
|---|---|
| ![Screen edges, chosen on a drawing of the screen](docs/images/edges.webp) | ![Keyboard shortcuts](docs/images/shortcuts.webp) |
| ![The welcome: theme, language and title bar](docs/images/welcome.webp) | **Native and light.** Written in Rust with [Slint](https://slint.dev). Everything is on screen in about a quarter of a second, it takes around 60 MB of memory, uses no processor while idle, and needs no graphics driver. |

## What it does

- **Finds settings by itself**: KDE's own schemas, KWin effects and scripts,
  GTK, screens, sound, services, Caelestia and other config files. What isn't
  installed isn't shown.
- **Groups them by what they do**, not by the program that stores them, with
  one search box for everything.
- **Shows instead of naming**: previews of themes, a map of the screens, title
  bar buttons you drag, shortcuts you press.
- **Yours to rearrange**: rename, move, hide or group settings from the window.
  Your edits are kept apart and survive updates.
- **Yours to paint**: seven themes, light, dark or with the colors of the
  system, and its own title bar or the one of KDE. A theme is a short text file.
- **Grows with a text file**, written by hand or by an AI assistant: the window
  has the guide to copy and the place to paste the answer, and lists the
  commands it would run before adding anything.
- English, Spanish, Portuguese, French, German and Italian.

## It is careful

- Before every change it saves what was there, and after it reads the value back.
- Everything can be undone, also from a text console: `dial undo`.
- Changes that could leave you without a screen go back by themselves in 15
  seconds unless you confirm them, even if the program dies.
- It asks the Plasma you have installed which settings and choices exist. When
  a new version changes one, that setting is shown locked, with the reason and
  a button that opens KDE's own page.
- It never runs as administrator. Those settings are shown, and changed in KDE.

Its settings were changed and undone one by one on Plasma 6.3 (Debian 13) and
6.8 (Fedora 44, openSUSE Tumbleweed), in containers: all but services and the
arrangement of screens, which need a real computer. On Plasma 5 it opens and explains itself, but does
not touch anything of KDE.

## Install

Get the file for your system from
[Releases](https://github.com/Amariless/Dial-Settings/releases/latest).
`SHA256SUMS` has the sum of each one.

| System | File |
|---|---|
| Any, without installing | `Dial-Settings-x86_64.AppImage` |
| Debian, Ubuntu, KDE neon | `dial-settings_1.0.1_amd64.deb` |
| Fedora, openSUSE | `dial-settings-1.0.1-1.x86_64.rpm` |
| Arch, CachyOS | `dial-settings-bin-1.0.1-1-x86_64.pkg.tar.zst`, or `PKGBUILD` with `makepkg -si` |

Once a day it asks GitHub whether there is a new version; that can be turned
off in its own section. It sends nothing else anywhere.

## From a terminal

```sh
dial search cursor
dial get kde.kwin/Windows.FocusPolicy
dial set kde.kwin/Windows.AutoRaise true
dial undo
dial check my-app.toml    # validate a descriptor and read its values
dial --at appearance      # open the window there
```

## Customize

All of it lives in `~/.config/dial` and is reloaded when it changes:

| Path | What |
|---|---|
| `dial.toml` | Preferences (the "Dial" section) |
| `themes/*.toml` | Themes; the format is explained in [`colores.toml`](data/themes/colores.toml) |
| `descriptors/*.toml` | Settings you added; see the [guide](data/llm-guide.md) |
| `overlays/*.toml` | Your titles, descriptions, order and hidden settings |
| `nav.toml` | Your own sections and page order, instead of [`data/nav.toml`](data/nav.toml) |
| `icons/*.svg` | Replacements for the icons in [`data/icons`](data/icons) |

[`schema/`](schema) has JSON Schemas for descriptors and overlays.

## Build

Needs Rust 1.95 or later.

```sh
./install.sh                     # build and install for your user
packaging/linux/build.sh         # all the packages, in a container
cargo test --workspace
DIAL_DATA_DIR=data cargo run     # edit data/ without rebuilding
```

[How it fits together](docs/ARCHITECTURE.md) ·
[Working with versions of KDE that don't exist yet](docs/PLASMA.md)

## License

[MIT](LICENSE). [Credits](CREDITS.md). Not made or endorsed by KDE.

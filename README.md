# Dial

Every setting of a KDE Plasma desktop in one window: Plasma itself, things you
normally change with commands, and third-party projects such as the Caelestia
shell. Native, written in Rust with [Slint](https://slint.dev).

The interface and the descriptions are in Spanish.

- **Finds settings by itself.** KDE's own schemas, KWin effects and scripts,
  GSettings, devices, services, Caelestia, and any other config file it can
  read in `~/.config`. What isn't installed isn't shown.
- **One organization.** Settings are grouped by what they do, not by the
  program that stores them. Similar ones link to each other.
- **Yours to rearrange.** Rename, describe, move, hide or group settings from
  the app. Your edits are kept apart and survive updates.
- **Extensible with a small TOML file**, written by hand or by an LLM: the app
  has the guide to copy and a place to paste the answer, and lists the
  commands it would run before adding it.
- **Themeable with another TOML file.** Four themes included; colors can
  follow Plasma or Caelestia live.
- **Careful.** Writes are atomic and checked by reading back, everything can
  be undone, risky changes revert by themselves unless confirmed, and root
  files go through a small helper with a fixed list of what it may touch.

## Install

Needs Rust 1.95 or later.

```sh
./install.sh              # for your user, plus the root helper
./install.sh --user       # without the helper
./install.sh --uninstall
```

## Command line

Everything the window does also works from a terminal:

```sh
dial search cursor
dial get kde.kwin/Windows.FocusPolicy
dial set kde.kwin/Windows.AutoRaise true
dial undo
dial check my-app.toml    # validate a descriptor and read its values
dial doctor               # problems in descriptors and edits
dial --at appearance/Colores
```

## Customize

All of it lives in `~/.config/dial` and is reloaded when it changes:

| Path | What |
|---|---|
| `dial.toml` | Preferences (the "Dial" page) |
| `themes/*.toml` | Themes; the format is explained in [`data/themes/sistema.toml`](data/themes/sistema.toml) |
| `descriptors/*.toml` | Settings you added; see [`data/llm-guide.md`](data/llm-guide.md) |
| `overlays/*.toml` | Your titles, descriptions, order and hidden settings |
| `nav.toml` | Your own topics and page order, instead of [`data/nav.toml`](data/nav.toml) |
| `icons/*.svg` | Replacements for the icons in [`data/icons`](data/icons) |

[`schema/`](schema) has JSON Schemas for descriptors and overlays.

## Develop

[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) explains how it fits together.

```sh
cargo test --workspace
cargo run                                    # the window
DIAL_DATA_DIR=data cargo run                 # edit data/ without rebuilding
SLINT_LIVE_PREVIEW=1 cargo run --features live-preview   # edit ui/ live
```

## License

MIT. Uses Slint under its royalty-free license.

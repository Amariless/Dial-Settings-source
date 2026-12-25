---
name: Dial Settings
description: Quiet green instrument panel for every setting of a KDE desktop.
colors:
  night-bg: "#18201e"
  night-panel: "#121917"
  night-surface: "#202a28"
  night-raised: "#2d3936"
  night-line: "#313e3a"
  night-text: "#e6efe9"
  night-dim: "#9db0a8"
  night-accent: "#8fd0c5"
  night-on-accent: "#0e211d"
  night-danger: "#f0917d"
  paper-bg: "#eef2ee"
  paper-panel: "#e2e9e3"
  paper-surface: "#f9fbf8"
  paper-raised: "#dfe7e1"
  paper-line: "#ccd7cf"
  paper-text: "#14211e"
  paper-dim: "#50625c"
  paper-accent: "#0d6e5b"
  paper-on-accent: "#f4faf6"
  paper-danger: "#b03a26"
rounded:
  control: "6px"
  card: "10px"
components:
  button-primary:
    backgroundColor: "{colors.night-accent}"
    textColor: "{colors.night-on-accent}"
    rounded: "{rounded.control}"
  card:
    backgroundColor: "{colors.night-surface}"
    textColor: "{colors.night-text}"
    rounded: "{rounded.card}"
---

# Design System: Dial Settings

## Overview

**Creative North Star: "The Instrument Panel"**

An operating surface. It is opened to find one thing, change it and leave, so
ambition shows as precision: things line up, answer at once and stay quiet.
The one gesture of character is the dial, in the icon and in the welcome.

Every value is a token of the `Theme` global (`crates/dial/ui/theme.slint`),
filled from `data/themes/*.toml`. The tokens above are the two themes that
"System" chooses between; the other five replace them.

**Key Characteristics:**
- Two or three tones of one hue instead of lines and shadows.
- One accent, for what is on, chosen or primary.
- Real previews instead of descriptions.

## Colors

Green so dark it reads as black, or paper with a green cast.

- **Accent** marks the current state: selected page, switch that is on, primary button.
- **Panel** is the sidebar, **bg** the page, **surface** the groups of settings, **raised** the controls.
- **Danger** is for errors and for closing.

**The Theme File Rule.** Widgets never contain a color, size or font. If a look
needs one, it is a token.

**The Any Scheme Rule.** A theme may be made of the colors of the user's desktop,
so states may not rely on the accent being green, or lighter than its background.

## Typography

The font of the system, at its size, unless the theme names another. Three
sizes: body, small (0.88) for descriptions and large (1.55) for page titles.
Weight, not size, separates headings from rows.

## Layout

Sidebar with the sections, a column with the pages (tabs when they are few),
and the settings, never wider than 840 px. Below that it narrows by steps: the
page column becomes tabs, the sidebar only icons, the buttons lose their
labels. It must be usable at 1366x768.

Control height comes from the size of the letter (2.2 times), and `density`
scales every gap.

## Elevation & Depth

Flat, with depth by tone. Only what floats over the page (lists, dialogs,
messages) has a shadow.

## Shapes

10 px for groups and the window, 6 px for controls. A maximized window has
square corners.

## Components

- **Row**: title and one line of description on the left, control on the right.
  A dot marks a changed value and an arrow puts it back.
- **Visual editors**: tiles, title bar, screen map, edges, shortcut keys. They
  take the full width under the title.
- **Title bar**: the user's buttons, in KDE's order, inside the theme.
- **Locked setting**: stays in its place, dimmed, with the reason and a button
  to KDE's page.
- **Message**: at the bottom, with Undo when it can be undone.

## Do's and Don'ts

### Do:
- **Do** show a change at once and settle it with what is read back.
- **Do** keep a setting in its place when it can't be changed, and say why.
- **Do** give every control a keyboard path, a focus ring and an accessible name.

### Don't:
- **Don't** animate controls for more than 140 ms (only the dial turns slower), or at all when the desktop has animations off.
- **Don't** rotate elements: the renderer doesn't; draw a path.
- **Don't** explain in a paragraph what a preview can show.

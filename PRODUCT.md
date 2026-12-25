# Product

<!-- impeccable:product-schema 1 -->

## Platform

adaptive

Desktop Linux: a native window in Rust and Slint for KDE Plasma 6. Not a web
page and not a phone app; `adaptive` is the closest value the tool accepts.

## Users

People who use KDE Plasma and change it often: they know what they want to
change, not which of KDE's pages, config files or commands holds it. Also
people coming from another system who find KDE's settings too many.

## Product Purpose

A more comfortable, intuitive and fast face for KDE's settings, with themes,
that also gathers what is normally changed with commands and what other
projects (Caelestia) keep in their own files. It succeeds when a setting is
found and changed faster than in KDE, and never leaves the desktop worse.

## Positioning

It asks the installed Plasma which settings exist instead of carrying a fixed
list, so it keeps working, or says why it doesn't, when KDE changes.

## Operating Context

Opened for a minute, beside the thing being changed. Often on small screens
(1366x768) and modest computers.

## Capabilities and Constraints

- Works fully on Plasma 6. On Plasma 5 it opens, explains and changes nothing of KDE.
- Function and future compatibility come before looks.
- A copy before every change, undo always, automatic return for risky ones.
- Administrator settings are shown and opened in KDE.
- Files nobody described are read-only until the user allows editing them.
- The program is `dial`; the public name is Dial Settings.

## Brand Commitments

The icon is a dial, a knob with marks. Everything is customizable, title bar
included. Starting theme: System.

## Evidence on Hand

Measurements and test results in `docs/DECISIONES.md`. Screenshots in
`docs/images`, taken in an isolated session. There are no testimonials or
usage figures.

## Product Principles

1. KDE has the last word: ask it, check it, and lock what can't be trusted.
2. Show the thing, not its name.
3. One place per setting, chosen by what it does.
4. If it describes a setting, a place or a look, it is data anyone can edit.
5. Light enough that opening it is never a decision.

## Accessibility & Inclusion

Every setting works with the keyboard and names itself to screen readers. Text
size, density and motion can be changed. Six languages.

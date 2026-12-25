# Working with versions of KDE that don't exist yet

Dial is a different face for settings that KDE owns, so KDE always has the
last word. This is how that is enforced.

## At run time

1. **The installed schemas decide.** Which settings exist, their file, group,
   type, choices, limits and default are read from the `.kcfg` files on this
   computer. Our texts (`data/curated`) only name things, order them or narrow
   a range. A choice we describe and KDE doesn't have is never offered; one
   that KDE adds shows up with KDE's own name.
2. **What we assumed is compared** with `data/plasma.tsv`, the settings of
   every version Dial was tested with. The result is a `Lock` (`guard.rs`):

   | Lock | When |
   |---|---|
   | `Changed` | its type isn't any of the known ones |
   | `Gone` | a newer Plasma no longer has it |
   | `Plasma(n)` | another major version: everything of KDE is read-only |
   | `Tool` | the program that applies it isn't installed |
   | `Admin` | it needs the administrator's password |
   | `Undescribed` | its file has no schema and the user hasn't allowed edits |

   A locked setting stays in its place, says why, and links to KDE's page
   (`modules` in `data/nav.toml`) if this version has it.
3. **Parts of KDE without a schema** (energy, KWin's built-in effects) name in
   `proof` the library that reads them. The key must appear in it.
4. **Right before writing** the schema is read again: KDE may have been
   updated with Dial open. The value must fit the type KDE declares.
5. **After writing** the file is read back. If the value isn't there, or any
   other key was lost, the file goes back to how it was and the change fails.
   Files that KDE itself would misread are never written.
6. **Going back.** Every change keeps its old value and a copy of the file.
   Changes that could leave the session unusable go back by themselves after
   15 seconds, even if Dial dies: a note on disk and a second process
   (`dial guard`) take care of it. From a text console, `dial undo` works too.

New settings, choices and modules need nothing from us: they appear.

## When a new Plasma comes out

```sh
tools/plasma-fixture.py ROOT 6.9.0   # ROOT: unpacked packages, or /
tools/known.sh                       # rebuilds data/plasma.tsv
cargo test -p dial-core --test plasma
```

Add the version to `VERSIONS` in `tests/plasma.rs`. A failure there names the
settings that changed; fix their entry in `data/curated`.

The schemas in `tests/plasma` belong to KDE and keep their licenses (GPL and
LGPL). They are test data and are not part of the program.

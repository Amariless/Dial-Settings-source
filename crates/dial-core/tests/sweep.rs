//! Changes every setting of a real Plasma and undoes it, with KDE's own
//! tools. It writes for real, so it only runs inside a throwaway container:
//! packaging/pruebas/plasma-real.sh

use dial_core::{Engine, Kind, Paths, Reading, Ref, Setting};
use serde_json::{Value, json};

/// A different value that the setting accepts.
fn other(s: &Setting, now: &Reading) -> Option<Value> {
    let v = now.effective().cloned();
    Some(match s.kind {
        Kind::Bool => json!(v != Some(json!(true))),
        Kind::Int | Kind::Float => {
            let (lo, hi) = (s.min.unwrap_or(0.0), s.max.unwrap_or(1e6));
            let step = if s.kind == Kind::Int {
                1.0
            } else {
                ((hi - lo) / 4.0).min(1.0)
            };
            let n = v.and_then(|v| v.as_f64()).unwrap_or(lo);
            let n = if n + step <= hi { n + step } else { n - step };
            if s.kind == Kind::Int {
                json!(n as i64)
            } else {
                json!((n * 1000.0).round() / 1000.0)
            }
        }
        Kind::Enum => dial_core::engine::options_of(s)
            .into_iter()
            .map(|o| o.value)
            .find(|o| Some(o) != v.as_ref())?,
        Kind::Color => json!(if v == Some(json!("#123456")) {
            "#654321"
        } else {
            "#123456"
        }),
        Kind::String | Kind::Path => json!("/tmp/dial prueba, ñ"),
        Kind::List => json!(["uno", "dos, tres"]),
        _ => return None,
    })
}

#[test]
#[ignore = "changes the real settings; run it with plasma-real.sh"]
fn every_setting_of_a_real_plasma() {
    assert!(std::path::Path::new("/.dockerenv").exists(), "only inside a container");
    let mut e = Engine::load(Paths::from_env());
    let snap = e.snapshot();
    println!(
        "Plasma {:?}, {} problems {:?}",
        snap.plasma,
        snap.problems.len(),
        snap.problems
    );
    let (mut good, mut locked, mut skipped, mut bad) = (0, 0, 0, Vec::new());
    for app in snap.apps.iter().filter(|a| a.shown()) {
        for s in app.visible() {
            let r = Ref::new(app.id(), &s.id);
            let name = format!("{}/{}", app.id(), s.id);
            if s.lock.is_some() {
                locked += 1;
                if e.write(&r, Some(json!(true))).is_ok_and(|w| w.entry.is_some()) {
                    bad.push(format!("{name}: locked, but it was written"));
                }
                continue;
            }
            // Needs systemd, or a screen.
            if app.id().starts_with("services.") || name == "screens/arrangement" {
                skipped += 1;
                continue;
            }
            let Ok(before) = e.read(&r) else {
                skipped += 1;
                continue;
            };
            let Some(new) = other(s, &before).filter(|_| !before.locked) else {
                skipped += 1;
                continue;
            };
            let result = e.write(&r, Some(new.clone())).and_then(|w| {
                let now = e.read(&r)?;
                e.settle();
                if w.entry.is_some() {
                    e.undo()?;
                    e.settle();
                }
                Ok((w, now, e.read(&r)?))
            });
            match result {
                Err(x) => bad.push(format!("{name} = {new}: {x}")),
                Ok((_, now, _)) if !now.effective().is_some_and(|v| dial_core::value::same(v, &new)) => {
                    bad.push(format!("{name} = {new}: reads {now:?}"))
                }
                Ok((w, ..)) if w.warnings.iter().any(|w| w.contains("still")) => {
                    bad.push(format!("{name}: changed, and said it didn't"))
                }
                Ok((.., after)) if after.stored != before.stored => {
                    bad.push(format!("{name}: was {before:?}, undone {after:?}"))
                }
                Ok(_) => good += 1,
            }
        }
    }
    println!(
        "changed and undone {good}, locked {locked}, skipped {skipped}, wrong {}",
        bad.len()
    );
    bad.iter().for_each(|b| println!("  {b}"));
    assert!(bad.is_empty());
}

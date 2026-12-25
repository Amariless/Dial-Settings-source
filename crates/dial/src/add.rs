//! Adding settings from text: what the user wrote or an LLM answered.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use dial_core::fsutil::{atomic_write, expand};
use dial_core::{Descriptor, tr};

fn file(id: &str) -> PathBuf {
    expand("$DIAL_CONFIG_DIR/descriptors").join(format!("{id}.toml"))
}

/// LLMs like to wrap code in a Markdown block.
fn unfence(t: &str) -> &str {
    let Some(start) = t.find("```") else { return t };
    let body = &t[start + 3..];
    let body = body.split_once('\n').map_or("", |x| x.1);
    body.split("```").next().unwrap_or(body)
}

fn parse(text: &str) -> Result<Descriptor, String> {
    let d = Descriptor::from_toml(unfence(text)).map_err(|e| e.to_string().trim().to_string())?;
    let id = &d.app.id;
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if id.is_empty() || id.starts_with('.') || !id.chars().all(ok) {
        return Err(tr!("app.id solo puede tener letras sin tilde, números, - y _"));
    }
    match d.problems().as_slice() {
        [] => Ok(d),
        p => Err(p.join("\n")),
    }
}

/// What to tell the user, and whether it can be added. Names every program
/// it would run, because adding a descriptor is trusting its commands.
pub fn check(text: &str) -> (String, bool) {
    if text.trim().is_empty() {
        return (String::new(), false);
    }
    let d = match parse(text) {
        Ok(d) => d,
        Err(e) => return (e, false),
    };
    let mut out = match d.setting.len() {
        1 => tr!("{}: un ajuste.", d.app.name),
        n => tr!("{}: {} ajustes.", d.app.name, n),
    };
    if file(&d.app.id).exists() {
        out += " ";
        out += &tr!("Reemplaza al que ya tenías.");
    }
    let files: BTreeSet<&str> = d.source.iter().filter_map(|s| s.path.as_deref()).collect();
    if !files.is_empty() {
        out += &format!(
            "\n{}",
            tr!("Archivos: {}", files.into_iter().collect::<Vec<_>>().join(", "))
        );
    }
    let commands = commands(&d);
    if !commands.is_empty() {
        out += &format!(
            "\n{}",
            tr!("Ejecuta: {}", commands.into_iter().collect::<Vec<_>>().join(" · "))
        );
    }
    (out, true)
}

fn commands(d: &Descriptor) -> BTreeSet<String> {
    let mut all: Vec<&Vec<String>> = d.app.requires.probe.iter().collect();
    all.extend(d.source.iter().flat_map(|s| &s.apply));
    for s in &d.setting {
        all.extend(s.read.iter().chain(&s.write).chain(&s.unset).chain(&s.apply));
        if let Some(dial_core::descriptor::OptionsFrom::Command(c)) = &s.options_from {
            all.push(c);
        }
    }
    all.into_iter().map(|c| c.join(" ")).collect()
}

/// Returns the id of the new app.
pub fn save(text: &str) -> Result<String, String> {
    let d = parse(text)?;
    let path = file(&d.app.id);
    atomic_write(&path, unfence(text).trim_start().as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(d.app.id)
}

/// Slint only copies from text fields, so this goes through wl-copy.
pub fn copy(text: &str) -> Result<(), String> {
    // It guesses other types, which many programs refuse to paste.
    let mut child = Command::new("wl-copy")
        .args(["--type", "text/plain;charset=utf-8"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("wl-copy: {e}"))?;
    let mut pipe = child.stdin.take().expect("stdin was piped");
    pipe.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    drop(pipe);
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "Claro:\n```toml\n[app]\nid = \"x\"\nname = \"X\"\n[[source]]\nid = \"f\"\nformat = \"command\"\n[[setting]]\nid = \"a\"\ntitle = \"A\"\ntype = \"string\"\nread = [\"cat\", \"/x\"]\nunset = [\"rm\", \"/y\"]\n```\nListo.";

    #[test]
    fn commands_are_announced() {
        dial_core::lang::select(Some("es"));
        let (t, ok) = check(GOOD);
        assert!(ok, "{t}");
        assert!(t.contains("Ejecuta: cat /x · rm /y"), "{t}");
    }

    #[test]
    fn bad_ids_never_reach_the_disk() {
        assert!(!check(&GOOD.replace("id = \"x\"", "id = \"../x\"")).1);
        assert!(!check("esto no es toml").1);
    }
}

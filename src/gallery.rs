//! First-party gallery. Installed tools use the ordinary extension lifecycle
//! and run local Rust transforms without a network service or interpreter.
use serde::Deserialize as _;
use crate::plugins::{Action, CommandSpec, MANIFEST, Manifest, Request};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{collections::HashSet, fs, path::Path};

pub fn catalogue() -> Vec<Manifest> {
    let tool = |name: &str, display: &str, description: &str, commands: &[(&str, &str)]| Manifest {
        name: format!("qstar-{name}"),
        display_name: display.into(),
        version: "1.0.0".into(),
        description: description.into(),
        author: "QStar".into(),
        commands: commands
            .iter()
            .map(|(id, title)| CommandSpec {
                id: id.to_string(),
                title: format!("{display}: {title}"),
                run: format!("qstar-local:{id}"),
                key: None,
            })
            .collect(),
        ..Default::default()
    };
    vec![
        tool(
            "json",
            "JSON Tools",
            "Format or compact JSON",
            &[("pretty", "Format JSON"), ("compact", "Compact JSON")],
        ),
        tool(
            "lines",
            "Line Tools",
            "Sort lines or remove duplicates",
            &[("sort", "Sort Lines"), ("unique", "Remove Duplicate Lines")],
        ),
        tool(
            "base64",
            "Base64",
            "Encode and decode UTF-8 text",
            &[("encode", "Encode Text"), ("decode", "Decode Text")],
        ),
        tool(
            "stats",
            "Text Stats",
            "Count words, characters and bytes",
            &[("stats", "Count Selection or File")],
        ),
    ]
}

pub fn install(root: &Path, name: &str) -> Result<String, String> {
    let entry = catalogue()
        .into_iter()
        .find(|e| e.name == name)
        .ok_or("Unknown extension")?;
    let manifest = serde_json::to_vec_pretty(&entry).map_err(|e| e.to_string())?;
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    if crate::plugins::scan(root).0.iter().any(|plugin| plugin.id() == name) {
        return Err("Already installed. Use Extensions: Run Extension Command.".into());
    }
    let dir = root.join(&entry.name);
    fs::create_dir(&dir).map_err(|e| format!("Cannot create {name}: {e}"))?;
    if let Err(err) = fs::write(dir.join(MANIFEST), manifest) {
        let _ = fs::remove_dir(&dir);
        return Err(err.to_string());
    }
    Ok(entry.display_name)
}

pub fn run(command: &str, req: &Request) -> Result<Vec<Action>, String> {
    let text = req
        .selection
        .as_ref()
        .map(|s| s.text.as_str())
        .filter(|s| !s.is_empty())
        .or(req.text.as_deref())
        .ok_or("Open a text file first.")?;
    let mut language = "text";
    let out = match command {
        "pretty" | "compact" => {
            // Preserve numeric literals, member order and duplicate keys.
            let mut source = serde_json::Deserializer::from_str(text);
            let mut bytes = Vec::new();
            serde::de::IgnoredAny::deserialize(&mut source)
                .and_then(|_| source.end())
                .map_err(|e| e.to_string())?;
            language = "json";
            let mut quoted = false;
            let mut escape = false;
            let mut depth = 0usize;
            let mut previous = 0;
            for b in text.bytes() {
                if quoted {
                    bytes.push(b);
                    if !escape && b == b'"' {
                        quoted = false;
                    }
                    escape = !escape && b == b'\\';
                    previous = b;
                    continue;
                }
                if b.is_ascii_whitespace() {
                    continue;
                }
                let closes = matches!(b, b'}' | b']');
                let opens = matches!(previous, b'{' | b'[');
                if closes {
                    depth -= 1;
                }
                if depth > 256 || bytes.len() > 32 * 1024 * 1024 {
                    return Err("JSON exceeds the formatting limit.".into());
                }
                if command == "pretty" {
                    if (opens && !closes) || (closes && !opens) || previous == b',' {
                        bytes.push(b'\n');
                        bytes.extend(std::iter::repeat_n(b' ', depth * 2));
                    } else if previous == b':' {
                        bytes.push(b' ');
                    }
                }
                quoted = b == b'"';
                if matches!(b, b'{' | b'[') {
                    depth += 1;
                }
                previous = b;
                bytes.push(b);
            }
            String::from_utf8(bytes).map_err(|e| e.to_string())?
        }
        "sort" | "unique" => {
            let mut lines: Vec<_> = text.lines().collect();
            if command == "sort" {
                lines.sort_unstable();
            } else {
                let mut seen = HashSet::new();
                lines.retain(|line| seen.insert(*line));
            }
            let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
            let mut out = lines.join(eol);
            if text.ends_with('\n') {
                out.push_str(eol);
            }
            out
        }
        "encode" => STANDARD.encode(text),
        "decode" => String::from_utf8(STANDARD.decode(text.trim()).map_err(|e| e.to_string())?)
            .map_err(|_| "Decoded data is not UTF-8 text.")?,
        "stats" => {
            return Ok(vec![Action::Notify {
                message: format!(
                    "{} words · {} characters · {} bytes",
                    text.split_whitespace().count(),
                    text.chars().count(),
                    text.len()
                ),
                title: Some("Text Stats".into()),
                level: None,
            }]);
        }
        _ => return Err("Unknown local tool.".into()),
    };
    Ok(vec![Action::ShowOutput {
        text: out,
        language: Some(language.into()),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::{self, Selection};
    #[test]
    fn gallery_install_is_local_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        for e in catalogue() {
            install(dir.path(), &e.name).unwrap();
            assert!(install(dir.path(), &e.name).is_err());
        }
        assert!(install(dir.path(), "../other").is_err());
        let (tools, errors) = plugins::scan(dir.path());
        assert!(errors.is_empty());
        assert_eq!(tools.len(), 4);
        for t in tools {
            for c in &t.manifest.commands {
                let text = if c.id == "decode" { "aGk=" } else { "{}" };
                assert!(
                    plugins::invoke(
                        &t,
                        &c.run,
                        &Request {
                            text: Some(text.into()),
                            ..Default::default()
                        }
                    )
                    .is_ok()
                );
            }
        }
    }
    fn output(id: &str, text: &str) -> String {
        let req = Request {
            selection: Some(Selection {
                text: text.into(),
                ..Default::default()
            }),
            text: Some("ignored".into()),
            ..Default::default()
        };
        match run(id, &req).unwrap().remove(0) {
            Action::ShowOutput { text, .. } => text,
            _ => panic!(),
        }
    }
    #[test]
    fn selected_text_round_trips() {
        let json = r#"{"z":[1.00,{},[]],"a":"one, two","a":"\"!"}"#;
        assert_eq!(output("compact", &output("pretty", json)), json);
        assert_eq!(output("pretty", "[1,2]"), "[\n  1,\n  2\n]");
        assert_eq!(output("decode", &output("encode", "🏁 హైదరాబాద్")), "🏁 హైదరాబాద్");
        assert_eq!(output("unique", "b\r\na\r\nb\r\n"), "b\r\na\r\n");
        assert_eq!(output("sort", "b\na"), "a\nb");
        assert!(
            run(
                "pretty",
                &Request {
                    text: Some("bad".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}

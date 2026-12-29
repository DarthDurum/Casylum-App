//! The YAML-ish header of SKILL.md, command and agent files. Deliberately
//! lenient: real files often carry unquoted colons, which strict YAML rejects.

use std::collections::BTreeMap;

/// Split `---\nkeys\n---\nbody`. Lists come back joined with ", ".
pub fn split(text: &str) -> (BTreeMap<String, String>, String) {
    let t = text.trim_start_matches('\u{feff}');
    let mut map = BTreeMap::new();
    let mut lines = t.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return (map, t.to_string());
    }
    let mut front = vec![];
    let mut closed = false;
    let mut used = t.find('\n').map(|i| i + 1).unwrap_or(t.len());
    for line in t[used..].split_inclusive('\n') {
        used += line.len();
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        front.push(line.trim_end_matches(['\r', '\n']));
    }
    if !closed {
        return (map, t.to_string());
    }
    let body = t[used..].trim_start_matches(['\r', '\n']).to_string();

    let indented = |l: &str| l.starts_with(' ') || l.starts_with('\t');
    let mut i = 0;
    while i < front.len() {
        let line = front[i];
        i += 1;
        if indented(line) || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        // Everything indented (or a top-level list item) belongs to this key.
        let mut rest = vec![];
        while i < front.len() && (indented(front[i]) || front[i].trim().is_empty() || (value.is_empty() && front[i].starts_with("- "))) {
            rest.push(front[i].trim());
            i += 1;
        }
        let value = if value.starts_with('|') || value.starts_with('>') {
            let sep = if value.starts_with('|') { "\n" } else { " " };
            rest.join(sep).trim().to_string()
        } else if value.is_empty() {
            if rest.iter().any(|l| l.starts_with("- ")) {
                rest.iter().filter_map(|l| l.strip_prefix("- ")).map(unquote).collect::<Vec<_>>().join(", ")
            } else {
                // A nested map (metadata, hooks): keep the raw lines.
                rest.join("\n").trim().to_string()
            }
        } else if value.starts_with('[') && value.ends_with(']') {
            value[1..value.len() - 1].split(',').map(|v| unquote(v.trim())).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(", ")
        } else {
            let mut v = value.to_string();
            for l in rest.iter().filter(|l| !l.is_empty()) {
                v.push(' ');
                v.push_str(l);
            }
            unquote(&v)
        };
        map.insert(key.trim().to_string(), value);
    }
    (map, body)
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 {
        if v.starts_with('"') && v.ends_with('"') {
            return v[1..v.len() - 1].replace("\\\"", "\"").replace("\\n", "\n");
        }
        if v.starts_with('\'') && v.ends_with('\'') {
            return v[1..v.len() - 1].replace("''", "'");
        }
    }
    v.to_string()
}

pub fn flag(map: &BTreeMap<String, String>, key: &str) -> Option<bool> {
    match map.get(key).map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("true" | "yes") => Some(true),
        Some("false" | "no") => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_block_scalars_lists_and_colons() {
        let (m, b) = super::split("---\nname: pdf\ndescription: >-\n  Work with PDFs.\n  Use when: a file ends in .pdf\nallowed-tools:\n  - Read\n  - \"Bash\"\ntags: [a, 'b']\nnote: Use when: needed\n---\n\nBody --- here\n");
        assert_eq!(m["name"], "pdf");
        assert_eq!(m["description"], "Work with PDFs. Use when: a file ends in .pdf");
        assert_eq!(m["allowed-tools"], "Read, Bash");
        assert_eq!(m["tags"], "a, b");
        assert_eq!(m["note"], "Use when: needed");
        assert_eq!(b, "Body --- here\n");
        assert!(super::split("no header").0.is_empty());
        assert_eq!(super::split("---\nunclosed").1, "---\nunclosed");
    }
}

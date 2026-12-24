//! Looks in a build's log for paths outside its work folder. A flag to look at the log, not a proof.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

const MOST: usize = 20;

/// Lower case, forward slashes, Git Bash's `/c/` as `c:/`, and `.` and `..` resolved.
fn plain(path: &str) -> String {
    let mut plain = path.replace('\\', "/").to_lowercase();
    while plain.contains("//") {
        plain = plain.replace("//", "/");
    }
    let bytes = plain.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_lowercase() && bytes[2] == b'/' {
        plain = format!("{}:{}", bytes[1] as char, &plain[2..]);
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in plain.split('/') {
        match part {
            "." => {}
            // The drive or the `~` stays.
            ".." if parts.len() > 1 => drop(parts.pop()),
            _ => parts.push(part),
        }
    }
    parts
        .join("/")
        .trim_end_matches(['/', '.', ':'])
        .to_string()
}

/// The relative paths in a text that climb two folders or more above the work folder, where other builds are. One
/// folder up is the build's private parent, which holds nothing else.
fn climbs(text: &str, whole: bool) -> impl Iterator<Item = &str> {
    let ends = move |c: char| {
        c == '\n' || c == '\r' || !whole && (c.is_whitespace() || "\"'`;,|<>()[]{}=&*?".contains(c))
    };
    text.split(ends).filter(|path| {
        // Addresses are no paths, and paths with a drive are read as absolute ones.
        if path.contains("://") || path.as_bytes().get(1) == Some(&b':') {
            return false;
        }
        let mut depth = 0;
        path.split(['/', '\\']).any(|part| {
            match part {
                "" | "." => {}
                ".." => depth -= 1,
                _ => depth += 1,
            }
            depth < -1
        })
    })
}

fn under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The absolute paths written in a text. `whole` is for a field that holds one path, spaces and all.
fn paths(text: &str, whole: bool) -> Vec<String> {
    let b = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let before = if i == 0 { b' ' } else { b[i - 1] };
        let next = |n: usize| b.get(i + n).copied().unwrap_or(0);
        let slash = |c: u8| c == b'/' || c == b'\\';
        let opens = before.is_ascii_whitespace() || b"\"'`=(<>".contains(&before);
        let drive = b[i].is_ascii_alphabetic()
            && next(1) == b':'
            && slash(next(2))
            && !before.is_ascii_alphanumeric();
        let bash = b[i] == b'/' && matches!(next(1), b'c' | b'd') && next(2) == b'/' && opens;
        let home = b[i] == b'~' && slash(next(1)) && opens;
        if !(drive || bash || home) {
            i += 1;
            continue;
        }
        let stop = |c: u8| {
            c == b'\n'
                || c == b'\r'
                || if b"\"'`".contains(&before) {
                    c == before
                } else if whole && i == 0 {
                    false
                } else {
                    c.is_ascii_whitespace() || b"\"'`;,|<>()&*?".contains(&c)
                }
        };
        let end = (i..b.len()).find(|&j| stop(b[j])).unwrap_or(b.len());
        // The ends are ASCII, so these are character boundaries.
        found.push(text[i..end].to_string());
        i = end.max(i + 1);
    }
    found
}

fn strings<'a>(value: &'a Value, key: &str, out: &mut Vec<(String, &'a str)>) {
    match value {
        Value::String(text) => out.push((key.to_string(), text)),
        Value::Array(items) => items.iter().for_each(|v| strings(v, key, out)),
        Value::Object(map) => map.iter().for_each(|(k, v)| strings(v, k, out)),
        _ => {}
    }
}

/// `allowed` are folders that do not count; a file in one of `temps` does not count when the run made it.
pub fn scan(log: &str, work: &Path, temps: &[&Path], allowed: &[&Path]) -> Vec<String> {
    let work = plain(&work.to_string_lossy());
    let work_name = work.rsplit('/').next().unwrap_or_default().to_string();
    let temps: Vec<String> = temps.iter().map(|p| plain(&p.to_string_lossy())).collect();
    let allowed: Vec<String> = allowed
        .iter()
        .map(|p| plain(&p.to_string_lossy()))
        .collect();
    let calls: Vec<Value> = log
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["type"] == "assistant")
        .flat_map(|line| {
            line["message"]["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|block| block["type"] == "tool_use")
        .collect();
    let written: BTreeSet<String> = calls
        .iter()
        .filter(|call| call["name"] == "Write")
        .filter_map(|call| call["input"]["file_path"].as_str())
        .map(plain)
        .collect();

    let mut outside = BTreeSet::new();
    for call in &calls {
        let mut inputs = Vec::new();
        strings(&call["input"], "", &mut inputs);
        for (key, text) in inputs {
            let whole = matches!(key.as_str(), "file_path" | "path" | "notebook_path");
            outside.extend(climbs(text, whole).map(|p| p.replace('\\', "/")));
            for path in paths(text, whole) {
                let p = plain(&path);
                // A path with spaces and no quotes is cut at its first space.
                let cut = format!("{p} ");
                let fine = under(&p, &work)
                    || under(&p, "c:/windows")
                    || allowed.iter().any(|a| under(&p, a) || a.starts_with(&cut))
                    || (temps.iter().any(|t| under(&p, t))
                        && (p.contains(&work_name) || written.contains(&p)));
                if !fine && p.len() > 1 {
                    outside.insert(p);
                }
            }
        }
    }
    outside.into_iter().take(MOST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str, input: Value) -> String {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": name, "input": input}]}})
            .to_string()
    }

    #[test]
    fn only_paths_outside_are_listed() {
        let log = [
            call(
                "Read",
                json!({"file_path": r"C:\Users\me\AppData\work\ab12\refs\a.png"}),
            ),
            call("Read", json!({"file_path": r"C:\Users\me\My Files\secret.txt"})),
            call(
                "Bash",
                json!({"command": "\"C:/Program Files/Blender 5.3/blender.exe\" -b -P /c/users/me/appdata/work/ab12/a.py"}),
            ),
            call(
                "Bash",
                json!({"command": "cat /d/other/notes.md; curl http://x.org/a; ls C:\\Program Files"}),
            ),
            call(
                "Write",
                json!({"file_path": r"C:\Temp\t.py", "content": "open(r'C:\\Temp\\t.py'); print('ok:\\n')"}),
            ),
            call(
                "PowerShell",
                json!({"command": r"Get-Content C:\Temp\other.txt; dir C:\Windows\Fonts"}),
            ),
            r#"{"type":"user","message":{"content":"C:\\not\\a\\call"}}"#.to_string(),
            // Inside the work folder, or no further than its private parent.
            call(
                "Bash",
                json!({"command": "cd out && python ../make.py ..; ls a/../b ...; curl http://x.org/../../c"}),
            ),
            call(
                "Read",
                json!({"file_path": r"C:\Users\me\AppData\work\ab12\refs\..\a.png"}),
            ),
            // Further up.
            call(
                "Bash",
                json!({"command": r"ls ../..; type refs\..\..\..\x.txt"}),
            ),
            call("Glob", json!({"pattern": "../../*/out"})),
            call(
                "Read",
                json!({"file_path": r"C:\Users\me\AppData\work\ab12\..\..\cd34\a.py"}),
            ),
        ]
        .join("\n");
        let found = scan(
            &log,
            Path::new(r"C:\Users\me\AppData\work\ab12"),
            &[Path::new(r"C:\Temp")],
            &[Path::new(r"C:\Program Files\Blender 5.3")],
        );
        assert_eq!(
            found,
            [
                "../..",
                "../../",
                "c:/temp/other.txt",
                "c:/users/me/appdata/cd34/a.py",
                "c:/users/me/my files/secret.txt",
                "d:/other/notes.md",
                "refs/../../../x.txt"
            ]
        );
    }
}

use std::path::{Component, Path};

use serde_json::{Value, json};

pub(crate) fn code_frame(entry: &Path, message: &str) -> Option<Value> {
    let directory = if entry.is_dir() {
        entry
    } else {
        entry.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."))
    };
    let base = directory.canonicalize().ok()?;
    let root = crate::bundle::canonical(&nsh_bundler::app_dir::app_dir(&base)).ok()?;
    let places = message.split(is_separator).filter_map(located_source).chain(syntax_error_place(message));
    places.into_iter().find_map(|(named, line, column)| {
        if is_library_name(named) {
            return None;
        }
        let path = crate::bundle::lexical_join(&root, named).canonicalize().ok()?;
        let relative = path.strip_prefix(&base).ok()?.to_path_buf();
        let source = std::fs::read_to_string(&path).ok()?;
        let lines: Vec<&str> = source.lines().collect();
        if line == 0 || line > lines.len() {
            return None;
        }
        let first = line.saturating_sub(2).max(1);
        let last = (line + 2).min(lines.len());
        let rows: Vec<Value> = (first..=last)
            .map(|number| json!({ "number": number, "text": lines[number - 1], "current": number == line }))
            .collect();
        Some(json!({ "file": relative.to_string_lossy().replace('\\', "/"), "line": line, "column": column, "lines": rows }))
    })
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | '\'' | '"')
}

fn syntax_error_place(message: &str) -> Option<(&str, usize, usize)> {
    // why: the bundler's syntax errors name the file on one line and draw `,-[line:column]` above the source below it.
    let at = message.find(",-[")?;
    let (line, column) = message[at + 3..].split_once(']')?.0.rsplit_once(':')?;
    let named = message[..at].split(is_separator).rfind(|token| is_source_name(token))?;
    Some((named, line.rsplit(':').next()?.parse().ok()?, column.parse().ok()?))
}

fn is_source_name(token: &str) -> bool {
    Path::new(token)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "tsx" | "ts" | "jsx" | "js"))
}

fn is_library_name(named: &str) -> bool {
    Path::new(named)
        .components()
        .find(|component| !matches!(component, Component::ParentDir | Component::CurDir))
        .and_then(|component| component.as_os_str().to_str())
        == Some("supermotion")
}

fn located_source(token: &str) -> Option<(&str, usize, usize)> {
    let token = token.trim_end_matches([',', '.', ';']);
    let mut parts = token.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let path = parts.next()?;
    is_source_name(path).then_some((path, line, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_name(path: &Path) -> String {
        path.file_name().expect("a directory name").to_string_lossy().into_owned()
    }

    #[test]
    fn a_message_frames_the_line_it_names_in_the_entry_directory() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let name = dir_name(dir.path());
        std::fs::write(dir.path().join("app.tsx"), "one\ntwo\nthree\nfour\nfive\nsix bad\nseven\neight\n").unwrap();
        let message = format!("error: uncaught exception: Error: no label\n    at Card (../{name}/app.tsx:6:28)");
        let frame = code_frame(&dir.path().join("app.tsx"), &message).expect("a frame");
        assert_eq!(frame["file"], "app.tsx");
        assert_eq!(frame["line"], 6);
        assert_eq!(frame["column"], 28);
        let rows = frame["lines"].as_array().expect("rows");
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], json!({ "number": 4, "text": "four", "current": false }));
        assert_eq!(rows[2], json!({ "number": 6, "text": "six bad", "current": true }));
        assert_eq!(code_frame(dir.path(), &message), Some(frame), "a directory entry frames the same files");
    }

    #[test]
    fn a_message_frames_a_file_in_a_subdirectory_and_skips_library_frames() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let name = dir_name(dir.path());
        std::fs::create_dir_all(dir.path().join("sub/ui")).unwrap();
        std::fs::create_dir_all(dir.path().join("supermotion")).unwrap();
        std::fs::write(dir.path().join("sub/ui/Card.tsx"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(dir.path().join("supermotion/index.tsx"), "one\ntwo\nthree\n").unwrap();
        let entry = dir.path().join("app.tsx");
        let message = format!("at Card (../{name}/sub/ui/Card.tsx:3:13)");
        let frame = code_frame(&entry, &message).expect("a frame in the subdirectory");
        assert_eq!(frame["file"], "sub/ui/Card.tsx");
        assert_eq!(frame["line"], 3);
        let library = "at Lib (supermotion/index.tsx:2:60)";
        assert!(code_frame(&entry, library).is_none(), "a library frame is not shown");
    }

    #[test]
    fn a_syntax_error_frames_the_line_drawn_below_its_file() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = dir.path().join("app.tsx");
        std::fs::write(&entry, "one\nconst a = = 3;\n").unwrap();
        let named = entry.display();
        let message = format!("{named}: {named}\n\n  x Unexpected token\n   ,-[2:11]\n 1 | one\n");
        let frame = code_frame(&entry, &message).expect("a frame");
        assert_eq!((&frame["file"], &frame["line"], &frame["column"]), (&json!("app.tsx"), &json!(2), &json!(11)));
    }

    #[test]
    fn a_message_names_no_frame_outside_the_entry_directory_or_past_its_end() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let name = dir_name(dir.path());
        std::fs::write(dir.path().join("app.tsx"), "one\ntwo\n").unwrap();
        let other = tempfile::tempdir().expect("another temp dir");
        std::fs::write(other.path().join("other.tsx"), "one\ntwo\n").unwrap();
        let other_name = dir_name(other.path());
        let entry = dir.path().join("app.tsx");
        assert!(code_frame(&entry, "no location here").is_none());
        assert!(
            code_frame(&entry, &format!("at f (../{other_name}/other.tsx:1:1)")).is_none(),
            "a file beside the entry directory is not read"
        );
        assert!(
            code_frame(&entry, &format!("at f (../{name}/app.tsx:9:1)")).is_none(),
            "a line past the end has no frame"
        );
        assert!(code_frame(&entry, &format!("at f (../{name}/app.tsx:0:1)")).is_none(), "line 0 has no frame");
        assert!(code_frame(&entry, "at f (../../secret.txt:1:1)").is_none(), "only source files are read");
    }
}

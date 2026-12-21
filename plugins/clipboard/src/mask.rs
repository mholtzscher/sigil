use sigil_core::Clip;
use std::{path::Path, sync::Arc};

#[derive(Clone)]
pub(super) enum Facts {
    Image,
    Files,
    Path(Arc<Path>),
    Text {
        characters: usize,
        lines: usize,
    },
    Code {
        language: Option<&'static str>,
        lines: usize,
    },
}

#[derive(Clone)]
pub(super) struct Mask {
    pub label: &'static str,
    pub symbol: &'static str,
    pub measure: Arc<str>,
    pub facts: Facts,
}

impl Mask {
    pub fn new(kind: &str, clip: &Clip, dimensions: Option<(u32, u32)>) -> Self {
        let ((label, symbol), measure, facts) = if let Some((w, h)) = dimensions {
            let image = match clip.source_app.as_deref() {
                Some("com.apple.screencaptureui" | "com.apple.screencapture") => {
                    ("Screenshot", "screenshot")
                }
                _ => ("Image", "image"),
            };
            (image, format!("{w} × {h}"), Facts::Image)
        } else if kind == "files" {
            (
                ("Files", "files"),
                count(clip.files.len(), "file"),
                Facts::Files,
            )
        } else {
            let (category, text) = if kind == "url" {
                (TextKind::Url, clip.url.as_deref().unwrap_or_default())
            } else {
                let text = clip.text.as_deref().unwrap_or_default();
                (classify(text), text)
            };
            let lines = text.lines().count();
            let code =
                |name, language| (name, count(lines, "line"), Facts::Code { language, lines });
            match category {
                TextKind::Path => {
                    // Snapshot compaction can cut through either of the last two components.
                    let path = Path::new(text);
                    let tail = path
                        .parent()
                        .and_then(Path::parent)
                        .and_then(|base| path.strip_prefix(base).ok())
                        .unwrap_or(path);
                    (
                        ("File path", "files"),
                        "File path".into(),
                        Facts::Path(tail.into()),
                    )
                }
                TextKind::Json => code(("JSON", "json"), Some("JSON")),
                TextKind::Shell => code(("Shell command", "terminal"), Some("Shell")),
                TextKind::Code => code(("Code snippet", "code"), None),
                TextKind::Url | TextKind::Plain => {
                    let name = if matches!(category, TextKind::Url) {
                        ("URL", "link")
                    } else {
                        ("Plain text", "text")
                    };
                    let characters = text.chars().count();
                    let measure = if lines > 1 {
                        count(lines, "line")
                    } else {
                        count(characters, "character")
                    };
                    (name, measure, Facts::Text { characters, lines })
                }
            }
        };
        Self {
            label,
            symbol,
            measure: measure.into(),
            facts,
        }
    }
    pub fn path<'a>(&'a self, clip: &'a Clip) -> Option<&'a Path> {
        match &self.facts {
            Facts::Path(path) => Some(path),
            Facts::Files if clip.files.len() == 1 => Some(&clip.files[0]),
            _ => None,
        }
    }
}

fn count(n: usize, unit: &str) -> String {
    let suffix = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{suffix}")
}

enum TextKind {
    Path,
    Url,
    Json,
    Shell,
    Code,
    Plain,
}

fn classify(text: &str) -> TextKind {
    if text.len() <= super::view::PREVIEW_LIMIT
        && (text.starts_with('/') || text.starts_with("~/"))
        && !text.contains(['\n', '\r', '\0'])
    {
        return TextKind::Path;
    }
    if text.len() > 16 * 1024 {
        return TextKind::Plain;
    }
    let text = text.trim();
    if text.starts_with(['{', '[']) && serde_json::from_str::<serde_json::Value>(text).is_ok() {
        return TextKind::Json;
    }
    if (text.starts_with("http://") || text.starts_with("https://"))
        && !text.contains(char::is_whitespace)
        && url::Url::parse(text).is_ok_and(|url| url.has_host())
    {
        return TextKind::Url;
    }
    if !text.is_empty() && text.lines().all(shell_command) {
        return TextKind::Shell;
    }
    if (["fn ", "pub fn ", "function ", "def ", "func "]
        .iter()
        .any(|prefix| text.starts_with(prefix))
        && text.contains('(')
        && (text.contains(") {") || text.contains("):") || text.contains(") ->")))
        || (["const ", "let ", "var "]
            .iter()
            .any(|prefix| text.starts_with(prefix))
            && text.contains(" = ")
            && (text.ends_with(';') || text.contains(" => ")))
    {
        return TextKind::Code;
    }
    TextKind::Plain
}

fn shell_command(line: &str) -> bool {
    let line = line.trim();
    let command = line.strip_prefix("$ ").unwrap_or(line);
    let Some((tool, args)) = command.split_once(' ') else {
        return false;
    };
    !args.contains('\r')
        && !args.trim().is_empty()
        && matches!(
            tool,
            "git"
                | "cargo"
                | "npm"
                | "pnpm"
                | "yarn"
                | "docker"
                | "kubectl"
                | "curl"
                | "ssh"
                | "sudo"
                | "brew"
                | "pip"
                | "ls"
                | "cd"
                | "grep"
        )
}

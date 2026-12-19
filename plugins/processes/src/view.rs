use super::scan::{Row, scan};
use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use sigil_core::{
    Accessory, Action, Clip, Effect, Form, Host, Icon, Item, Latest, Outcome, Payload, Screen,
    Section, Shortcut, View,
};
use std::{cmp::Reverse, time::Duration};

impl Row {
    fn key(&self) -> String {
        format!("{}:{}", self.pid, self.start)
    }

    fn item(&self) -> Item {
        let key = self.key();
        let subtitle = if self.ports.is_empty() {
            self.executable.clone()
        } else {
            self.ports
                .iter()
                .map(|p| format!(":{p}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        Item::new(
            key.clone(),
            &self.name,
            Action::new("Terminate Process", Payload(format!("term:{key}").into())),
        )
        .subtitle(subtitle)
        .icon(Icon::Symbol("process"))
        .accessory(Accessory::Tag(format!("PID {}", self.pid)))
        .accessory(Accessory::Text(if self.memory < 1_000_000 {
            format!("{} KB", self.memory / 1_000)
        } else {
            format!("{} MB", self.memory / 1_000_000)
        }))
        .action(
            Action::new("Force Kill", Payload(format!("kill:{key}").into()))
                .shortcut(Shortcut("cmd+enter")),
        )
        .action(Action::new(
            "Copy PID",
            Effect::Copy(Clip::text(self.pid.to_string())),
        ))
    }
}

pub(super) fn items(rows: &[Row], query: &str) -> Vec<Item> {
    let query = query.trim();
    if query.is_empty() {
        return rows.iter().map(Row::item).collect();
    }
    let digits = query.strip_prefix(':').unwrap_or(query);
    let number = digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse::<u32>().ok())
        .flatten();
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut matcher = Matcher::default();
    let mut buf = Vec::new();
    let mut score = |text: &str| pattern.score(Utf32Str::new(text, &mut buf), &mut matcher);
    let mut hits = Vec::new();
    for row in rows {
        if number.is_some_and(|n| row.pid == n || row.ports.iter().any(|&p| u32::from(p) == n)) {
            hits.push((u32::MAX, row));
        } else if let Some(rank) = score(&row.name).max(score(&row.command)) {
            hits.push((rank, row));
        }
    }
    hits.sort_by_key(|(rank, _)| Reverse(*rank));
    hits.into_iter().map(|(_, row)| row.item()).collect()
}

pub(super) struct Picker {
    pending: Latest<Result<Vec<Row>, String>>,
    rows: Vec<Row>,
    query: String,
    section: Section,
}

impl Picker {
    pub fn new(host: &Host) -> Self {
        let pending = host.latest();
        pending.request(|| scan(std::process::id()));
        Self {
            pending,
            rows: Vec::new(),
            query: String::new(),
            section: Section {
                title: Some("Loading…".into()),
                items: Vec::new(),
            },
        }
    }
}

impl View for Picker {
    fn title(&self) -> &str {
        "Kill Process"
    }
    fn placeholder(&self) -> &str {
        "Search by name, command line, PID or port"
    }

    fn set_query(&mut self, query: &str) {
        self.query = query.into();
        self.section.items = items(&self.rows, query);
    }

    fn poll(&mut self) -> bool {
        let Some(rows) = self.pending.take() else {
            return false;
        };
        self.rows = match rows {
            Ok(rows) => {
                self.section.title = None;
                rows
            }
            Err(error) => {
                self.section.title = Some(error);
                Vec::new()
            }
        };
        self.section.items = items(&self.rows, &self.query);
        true
    }

    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: std::slice::from_ref(&self.section),
        }
    }

    fn perform(&mut self, payload: Payload, host: &Host) -> Outcome {
        let Some((action @ ("term" | "kill"), key)) = payload.0.split_once(':') else {
            return Outcome::Done(vec![]);
        };
        let Some(row) = self.rows.iter().find(|r| r.key() == key).cloned() else {
            host.emit(vec![Effect::Hud("Process already exited".into())]);
            return Outcome::Done(vec![]);
        };
        Outcome::Push(Box::new(Confirm {
            row,
            force: action == "kill",
        }))
    }
}

struct Confirm {
    row: Row,
    force: bool,
}

impl View for Confirm {
    fn title(&self) -> &str {
        if self.force {
            "Force Kill"
        } else {
            "Terminate Process"
        }
    }

    fn screen(&self) -> Screen<'_> {
        let verb = if self.force {
            "Force Kill"
        } else {
            "Terminate"
        };
        Screen::Form(Form {
            fields: vec![],
            submit_title: format!("{verb} {}", self.row.label()),
        })
    }

    fn submit(&mut self, host: &Host) -> Outcome {
        let row = self.row.clone();
        let force = self.force;
        let worker = host.clone();
        host.spawn(move || {
            let label = row.label();
            match row.signal(force) {
                Err(message) => worker.emit(vec![Effect::Hud(message)]),
                Ok(()) => {
                    let delayed = worker.clone();
                    worker.spawn_after(Duration::from_secs(1), move || {
                        let message = match row.live_start() {
                            Ok(Some(start)) if start == row.start => {
                                let suffix = if force { "" } else { ". Try Force Kill." };
                                format!("{label} is still running{suffix}")
                            }
                            Ok(_) if force => format!("Killed {label}"),
                            Ok(_) => format!("Terminated {label}"),
                            Err(error) => error,
                        };
                        delayed.emit(vec![Effect::Hud(message)]);
                    });
                }
            }
        });
        Outcome::Done(vec![Effect::Close])
    }
}

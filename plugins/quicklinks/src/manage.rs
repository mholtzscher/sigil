use super::*;

pub(super) struct Manage {
    plugin: Quicklinks,
    query: String,
    version: u64,
    sections: Vec<Section>,
}

fn create() -> Action {
    Action::new("Create Quicklink", Payload("create".into())).shortcut(Shortcut("cmd+n"))
}

impl Manage {
    pub(super) fn new(plugin: Quicklinks) -> Self {
        let mut view = Self {
            plugin,
            query: String::new(),
            version: 0,
            sections: vec![],
        };
        view.rebuild();
        view
    }

    fn rebuild(&mut self) {
        let catalog = self.plugin.catalog.lock().unwrap();
        self.version = catalog.version;
        let mut saved = vec![];
        let mut config = vec![];
        for (id, link) in catalog.links() {
            if !self.query.is_empty()
                && ![&link.name, &link.url]
                    .into_iter()
                    .chain(link.keyword.iter())
                    .any(|s| s.to_lowercase().contains(&self.query))
            {
                continue;
            }
            let Some(item) = link.item(id, &catalog, None) else {
                continue;
            };
            let items = match id {
                LinkId::App(_) => &mut saved,
                LinkId::Config(_) => &mut config,
            };
            items.push(
                item.action(
                    Action::new(
                        "Duplicate",
                        payload(catalog.revision, id, Operation::Duplicate),
                    )
                    .shortcut(Shortcut("cmd+d")),
                )
                .action(create()),
            );
        }
        self.sections.clear();
        if self.query.is_empty() || (saved.is_empty() && config.is_empty()) {
            self.sections.push(Section {
                title: None,
                items: vec![
                    Item::new("create", "Create Quicklink", create())
                        .icon(Icon::Symbol("link-plus")),
                ],
            });
        }
        for (title, items) in [("Saved in Sigil", saved), ("config.toml", config)] {
            if !items.is_empty() {
                self.sections.push(Section {
                    title: Some(title.into()),
                    items,
                });
            }
        }
    }
}

impl View for Manage {
    fn title(&self) -> &str {
        "Manage Quicklinks"
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List {
            sections: &self.sections,
        }
    }
    fn set_query(&mut self, q: &str) {
        self.query = q.to_lowercase();
        self.rebuild();
    }
    fn poll(&mut self) -> bool {
        if self.version == self.plugin.catalog.lock().unwrap().version {
            return false;
        }
        self.rebuild();
        true
    }
    fn perform(&mut self, p: Payload, host: &Host) -> Outcome {
        if p.0.as_ref() == "create" {
            return Outcome::Push(self.plugin.create(Origin::Manage));
        }
        self.plugin.dispatch(p, host, Origin::Manage)
    }
}

pub(super) struct Confirm {
    pub catalog: Arc<Mutex<Catalog>>,
    pub revision: u64,
    pub id: LinkId,
    pub name: String,
}

impl View for Confirm {
    fn title(&self) -> &str {
        "Delete Quicklink"
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Form(Form {
            fields: vec![],
            submit_title: format!("Delete “{}”", self.name),
        })
    }
    fn submit(&mut self, host: &Host) -> Outcome {
        match self.id {
            LinkId::Config(i) => config::change(
                &self.catalog,
                self.revision,
                config::Change::Existing(i, None),
                Origin::Manage,
                host,
            ),
            LinkId::App(i) => {
                let mut catalog = self.catalog.lock().unwrap();
                if catalog.revision != self.revision {
                    return hud("Quicklink changed");
                }
                let mut next = catalog.saved.clone();
                if next.links.remove(&i).is_none() {
                    return hud("Quicklink unavailable");
                }
                match catalog.commit(host, next) {
                    Ok(()) => Outcome::Done(deleted()),
                    Err(e) => hud(format!("Cannot delete quicklink: {e}")),
                }
            }
        }
    }
}

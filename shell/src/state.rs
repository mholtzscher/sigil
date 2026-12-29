use sigil_core::Hit;

/// Indices are local to a snapshot; refresh resolves the old identity in the new one.
#[derive(Default)]
pub(crate) struct Selection {
    pub hits: Vec<Hit>,
    pub index: usize,
    pub action: Option<usize>,
}

impl Selection {
    /// Empty results have no implicit primary action.
    pub fn selected(&self) -> Option<&Hit> {
        self.hits.get(self.index)
    }
    /// Retain the selected item across catalog updates, falling back to the top match.
    pub fn replace(&mut self, hits: Vec<Hit>) {
        let retained = self
            .selected()
            .and_then(|old| hits.iter().position(|h| h.item == old.item));
        self.index = retained.unwrap_or_default();
        if retained.is_none()
            || self
                .action
                .is_some_and(|i| i >= hits[self.index].data.actions.len())
        {
            self.action = None
        }
        self.hits = hits;
    }
    /// Open at the primary action, or dismiss the existing menu.
    pub fn toggle(&mut self) {
        self.action = if self.action.is_none() && self.selected().is_some() {
            Some(0)
        } else {
            None
        };
    }
    /// Both lists wrap around in either direction.
    pub fn step(&mut self, down: bool) {
        let Some(hit) = self.selected() else { return };
        let next = |i: usize, n: usize| if down { (i + 1) % n } else { (i + n - 1) % n };
        if let Some(i) = self.action {
            self.action = Some(next(i, hit.data.actions.len()))
        } else {
            self.index = next(self.index, self.hits.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigil_core::*;
    fn hit(name: &str) -> Hit {
        let action = Action::new("A", Effect::Hud("A".into()));
        Hit {
            item: ItemRef {
                plugin: PluginId("test"),
                key: name.into(),
            },
            stratum: Stratum::Normal,
            score: 0,
            data: Item::new(name, name, action.clone()).action(action).into(),
        }
    }
    #[test]
    fn navigation() {
        let mut s = Selection::default();
        s.toggle();
        s.step(true);
        assert_eq!(s.action, None);
        s.replace(vec![hit("a"), hit("b")]);
        s.step(false);
        assert_eq!(s.index, 1);
        s.replace(vec![hit("b"), hit("a")]);
        assert_eq!(s.index, 0);
        s.toggle();
        s.step(false);
        assert_eq!(s.action, Some(1));
        assert_eq!(s.index, 0);
        s.step(true);
        assert_eq!(s.action, Some(0));
        s.toggle();
        assert_eq!(s.action, None);
        s.toggle();
        s.replace(vec![hit("c")]);
        assert_eq!(s.action, None);
    }
}

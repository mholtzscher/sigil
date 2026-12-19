use super::*;
use std::sync::Weak;

const COLUMNS: u8 = 4;
const THUMBNAIL_RADIUS: usize = 48;
const CREDIT: &str = "Powered by KLIPY";
// Recent is local and remains available if an automatically skipped page fails.
type Response = (Vec<GifItem>, Result<Results, (u32, String)>);

type Reply = Mutex<Option<Response>>;

impl Shared {
    fn load(
        &self,
        host: &Host,
        q: &str,
        mut page: u32,
        mut results: Results,
        mut recent: Vec<GifItem>,
        reply: &Weak<Reply>,
    ) -> Option<Response> {
        if self.stopped() {
            return None;
        }
        reply.upgrade()?;
        if page == 1 {
            if q.is_empty() {
                recent = self.recent(host);
            }
            let mut cache = self.results.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(index) = cache.iter().position(|(key, _)| key == q) {
                let hit = cache.remove(index)?;
                results = hit.1.clone();
                cache.push_front(hit);
                return Some((recent, Ok(results)));
            }
        }
        let id = self.customer(host);
        let mut seen: HashSet<_> = results.items.iter().map(|i| i.slug.clone()).collect();
        for _ in 0..=3 {
            if self.stopped() {
                return None;
            }
            reply.upgrade()?;
            let response = if q.is_empty() {
                self.provider.trending(page, id)
            } else {
                self.provider.search(q, page, id)
            };
            if self.stopped() {
                return None;
            }
            reply.upgrade()?;
            let response = match response {
                Ok(p) => p,
                Err(err) => return Some((recent, Err((page, err)))),
            };
            let previous = results.items.len();
            results.items.extend(
                response
                    .items
                    .into_iter()
                    .filter(|i| seen.insert(i.slug.clone())),
            );
            results.next = if response.has_next {
                page.checked_add(1)
            } else {
                None
            };
            results.show_more = results.next.is_some() && results.items.len() == previous;
            if results.items.len() != previous {
                break;
            }
            let Some(next) = results.next else { break };
            page = next;
        }
        let mut cache = self.results.lock().unwrap_or_else(|e| e.into_inner());
        reply.upgrade()?;
        cache.retain(|(key, _)| key != q);
        cache.push_front((q.to_owned(), results.clone()));
        cache.truncate(50);
        Some((recent, Ok(results)))
    }
}
struct Grid {
    shared: Arc<Shared>,
    host: Host,
    query: String,
    reply: Arc<Reply>,
    window: Arc<()>,
    detail_slot: Arc<OnceLock<ImageSrc>>,
    loading: bool,
    results: Results,
    recent: Vec<GifItem>,
    sections: Vec<Section>,
    preview_version: u64,
    selected: Option<ItemKey>,
}

pub(super) fn grid(shared: Arc<Shared>, host: Host, q: &str) -> Box<dyn View> {
    let mut grid = Grid {
        shared,
        reply: Arc::default(),
        detail_slot: Arc::default(),
        host,
        query: q.into(),
        window: Arc::new(()),
        loading: false,
        results: Results::default(),
        recent: vec![],
        sections: vec![],
        preview_version: 0,
        selected: None,
    };
    if grid.shared.enabled {
        grid.request(1)
    } else {
        grid.message(
            "Add a Klipy API key",
            "key",
            Action::new(
                "Copy Configuration",
                Effect::Copy(Clip::text("[plugins.gif]\napi_key = \"…\"")),
            ),
        );
    }
    Box::new(grid)
}

impl Grid {
    fn message(&mut self, title: &str, symbol: &'static str, action: Action) {
        self.sections = vec![Section {
            title: Some(CREDIT.into()),
            items: vec![Item::new("message", title, action).icon(Icon::Symbol(symbol))],
        }];
    }
    fn request(&mut self, page: u32) {
        if self.loading || self.shared.stopped() {
            return;
        }
        self.loading = true;
        if self.results.show_more
            && let Some(section) = self.sections.last_mut()
        {
            section.items.pop();
            self.results.show_more = false;
        }
        // Each request owns a fresh reply slot. Replacing it cancels queued work
        // and makes a late reply unreachable, including during the debounce.
        self.reply = Arc::default();
        let reply = Arc::downgrade(&self.reply);
        let (shared, host, q) = (self.shared.clone(), self.host.clone(), self.query.clone());
        let results = self.results.clone();
        let recent = self.recent.clone();
        let debounce = page == 1 && !q.is_empty();
        let run = move || {
            let Some(response) = shared.load(&host, &q, page, results, recent, &reply) else {
                return;
            };
            if !shared.stopped()
                && let Some(slot) = reply.upgrade()
            {
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(response);
                host.wake();
            }
        };
        if debounce {
            self.host.spawn_after(Duration::from_millis(300), run)
        } else {
            self.host.spawn(run)
        }
    }
    fn append_more(&mut self) {
        if let Some(section) = self.sections.last_mut() {
            section.items.push(
                Item::new(
                    "more",
                    "Load More",
                    Action::new("Load More", Payload("more".into())),
                )
                .icon(Icon::Symbol("gif")),
            );
        }
    }
    fn build(&mut self) {
        self.sections.clear();
        let section = |title: &str, items: &[GifItem]| Section {
            title: Some(title.into()),
            items: items
                .iter()
                .map(|item| {
                    let action = |name: &'static str, op: &str| {
                        Action::new(name, Payload(format!("{op}:{}", item.slug).into()))
                    };
                    Item::new(
                        format!("{title}/{}", item.slug),
                        &item.title,
                        action("Paste GIF", "paste"),
                    )
                    .action(action("Copy GIF", "copy").shortcut(Shortcut("cmd+enter")))
                    .action(action("Copy URL", "url").shortcut(Shortcut("cmd+shift+c")))
                    .subtitle(CREDIT)
                })
                .collect(),
        };
        if !self.recent.is_empty() {
            self.sections.push(section("Recent", &self.recent));
        }
        self.sections.push(section(
            if self.query.is_empty() {
                "Trending"
            } else {
                "Results"
            },
            &self.results.items,
        ));
        if self.results.show_more {
            self.append_more();
        }
        let center = self
            .selected
            .as_ref()
            .and_then(|key| self.lookup(key))
            .map_or(0, |(index, _)| index);
        self.thumbnails(center);
        self.refresh_icons();
    }
    // Flatten Recent and Trending into one navigation order.
    fn lookup(&self, key: &ItemKey) -> Option<(usize, &GifItem)> {
        let index = self
            .sections
            .iter()
            .flat_map(|s| &s.items)
            .position(|row| &row.key == key)?;
        Some((
            index,
            self.recent.iter().chain(&self.results.items).nth(index)?,
        ))
    }
    fn thumbnails(&self, center: usize) {
        let start = center.saturating_sub(THUMBNAIL_RADIUS);
        for item in self
            .recent
            .iter()
            .chain(&self.results.items)
            .skip(start)
            .take(center + THUMBNAIL_RADIUS + 1 - start)
        {
            self.preview(item, false);
        }
    }
    fn refresh_icons(&mut self) {
        let cache = self
            .shared
            .previews
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.preview_version = cache.version;
        for (row, item) in self
            .sections
            .iter_mut()
            .flat_map(|s| &mut s.items)
            .zip(self.recent.iter().chain(&self.results.items))
        {
            let id = hash((&item.slug, &item.preview));
            row.icon = cache.thumbnail(id).map_or(Icon::None, Icon::Image);
        }
    }
    fn preview(&self, item: &GifItem, detail: bool) {
        let (url, target) = if detail {
            (&item.gif, Target::Detail(Arc::downgrade(&self.detail_slot)))
        } else {
            (
                &item.preview,
                Target::Thumbnail(Arc::downgrade(&self.window)),
            )
        };
        let id = hash((&item.slug, url));
        let mut cache = self
            .shared
            .previews
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.shared.stopped() {
            return;
        }
        if !detail && (cache.touch(id) || cache.downloading.contains(&id)) {
            return;
        }
        cache.queue.retain(|job| job.target.current());
        if !detail
            && cache
                .queue
                .iter()
                .any(|job| job.id == id && matches!(job.target, Target::Thumbnail(_)))
        {
            return;
        }
        let job = Job {
            id,
            url: url.clone(),
            target,
        };
        if detail {
            cache.queue.push_front(job)
        } else {
            cache.queue.push_back(job)
        }
        if cache.workers < 6 {
            cache.workers += 1;
            drop(cache);
            let shared = self.shared.clone();
            let host = self.host.clone();
            self.host.spawn(move || shared.load_previews(host));
        }
    }
}
impl View for Grid {
    fn title(&self) -> &str {
        "Search GIFs · Powered by KLIPY"
    }
    fn initial_query(&self) -> String {
        self.query.clone()
    }
    fn placeholder(&self) -> &str {
        "Search KLIPY"
    }
    fn set_query(&mut self, q: &str) {
        if !self.shared.enabled || q.trim() == self.query {
            return;
        }
        self.window = Arc::new(());
        self.detail_slot = Arc::default();
        self.query = q.trim().into();
        self.results = Results::default();
        self.recent.clear();
        self.sections.clear();
        self.selected.take();
        self.loading = false;
        self.request(1);
    }
    fn poll(&mut self) -> bool {
        if self.shared.stopped() {
            return false;
        }
        let response = self.reply.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((recent, response)) = response {
            self.loading = false;
            match response {
                Ok(results) => {
                    self.recent = recent;
                    self.results = results;
                    self.build();
                }
                Err((page, err)) if page > 1 => {
                    let initial = self.results.next.is_none();
                    self.results.next = Some(page);
                    self.results.show_more = true;
                    if initial {
                        self.recent = recent;
                        self.build();
                    } else {
                        self.append_more();
                    }
                    self.host.emit(vec![Effect::Hud(err)]);
                }
                Err((_, err)) => {
                    self.results = Results::default();
                    self.recent.clear();
                    self.message(
                        &err,
                        "warning",
                        Action::new("Retry", Payload("retry".into())),
                    );
                }
            }
            return true;
        }
        if self.preview_version
            != self
                .shared
                .previews
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .version
        {
            self.refresh_icons();
            return true;
        }
        false
    }
    fn screen(&self) -> Screen<'_> {
        Screen::Grid {
            columns: COLUMNS,
            sections: &self.sections,
        }
    }
    fn selected(&mut self, key: Option<&ItemKey>) {
        if self.selected.as_ref() == key {
            return;
        }
        self.selected = key.cloned();
        self.detail_slot = Arc::default();
        self.window = Arc::new(());
        let Some((index, item)) = key.and_then(|k| self.lookup(k)) else {
            return;
        };
        self.preview(item, true);
        self.thumbnails(index);
        if let Some(row) = index.checked_sub(self.recent.len())
            && row / COLUMNS as usize == (self.results.items.len() - 1) / COLUMNS as usize
            && let Some(page) = self.results.next
        {
            self.request(page);
        }
    }
    fn detail(&self, key: &ItemKey) -> Option<Detail> {
        let (_, item) = self.lookup(key)?;
        let image = self
            .detail_slot
            .get()
            .filter(|_| self.selected.as_ref() == Some(key))
            .cloned()
            .or_else(|| {
                self.shared
                    .previews
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .thumbnail(hash((&item.slug, &item.preview)))
            });
        Some(Detail {
            markdown: item.title.clone(),
            image,
            metadata: vec![("Source".into(), CREDIT.into())],
        })
    }
    fn perform(&mut self, p: Payload, host: &Host) -> Outcome {
        if self.shared.stopped() {
            return Outcome::Done(vec![]);
        }
        if &*p.0 == "more"
            && self.results.show_more
            && let Some(page) = self.results.next
        {
            self.request(page);
        }
        if &*p.0 == "retry" && self.shared.enabled {
            self.request(1);
        }
        if let Some((op, slug)) = p.0.split_once(':')
            && matches!(op, "paste" | "copy" | "url")
            && let Some(item) = self
                .recent
                .iter()
                .chain(&self.results.items)
                .find(|i| i.slug == slug)
                .cloned()
        {
            let shared = self.shared.clone();
            let worker = host.clone();
            let copy = op == "copy";
            if op == "url" {
                let clip = Clip::text(&item.gif);
                host.spawn(move || shared.record(&worker, item));
                return Outcome::Done(vec![Effect::Copy(clip)]);
            }
            host.spawn(move || {
                if shared.stopped() {
                    return;
                }
                let download = shared.download(&item);
                if shared.stopped() {
                    return;
                }
                let effect = match download {
                    Ok(clip) => {
                        shared.record(&worker, item);
                        if copy {
                            Effect::Copy(clip)
                        } else {
                            Effect::Paste(clip)
                        }
                    }
                    Err(_) => Effect::Hud("Couldn't download GIF".into()),
                };
                if !shared.stopped() {
                    worker.emit(vec![effect]);
                }
            });
        }
        Outcome::Done(vec![])
    }
}

// A job never keeps its selection alive. One detail slot holds at most
// LIMIT bytes, independently of the shared 64 MiB thumbnail LRU.
enum Target {
    Thumbnail(Weak<()>),
    Detail(Weak<OnceLock<ImageSrc>>),
}
impl Target {
    fn current(&self) -> bool {
        match self {
            Self::Thumbnail(window) => window.strong_count() > 0,
            Self::Detail(slot) => slot.strong_count() > 0,
        }
    }
}
struct Job {
    id: u64,
    url: String,
    target: Target,
}
#[derive(Default)]
pub(super) struct Previews {
    version: u64,
    workers: usize,
    downloading: HashSet<u64>,
    queue: VecDeque<Job>,
    bytes: usize,
    images: VecDeque<(u64, Arc<[u8]>)>,
}
impl Previews {
    pub(super) fn clear_queue(&mut self) {
        self.queue.clear();
    }
    fn thumbnail(&self, id: u64) -> Option<ImageSrc> {
        self.images
            .iter()
            .find(|v| v.0 == id)
            .map(|(_, data)| ImageSrc::Bytes {
                id,
                data: data.clone(),
            })
    }
    fn touch(&mut self, id: u64) -> bool {
        let Some(index) = self.images.iter().position(|v| v.0 == id) else {
            return false;
        };
        if let Some(entry) = self.images.remove(index) {
            self.images.push_front(entry);
        }
        true
    }
    fn insert(&mut self, id: u64, data: Arc<[u8]>) {
        self.bytes += data.len();
        self.images.push_front((id, data));
        while self.bytes > 64 * MIB || self.images.len() > 256 {
            if let Some((_, data)) = self.images.pop_back() {
                self.bytes -= data.len();
            }
        }
    }
}
impl Shared {
    fn load_previews(&self, host: Host) {
        loop {
            let mut cache = self.previews.lock().unwrap_or_else(|e| e.into_inner());
            let Some(Job { id, url, target }) = cache.queue.pop_front() else {
                cache.workers -= 1;
                return;
            };
            if self.stopped() || !target.current() {
                continue;
            }
            if matches!(target, Target::Thumbnail(_)) {
                cache.downloading.insert(id);
            }
            drop(cache);
            let response = self.provider.fetch(&url, LIMIT);
            let mut cache = self.previews.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(target, Target::Thumbnail(_)) {
                cache.downloading.remove(&id);
            }
            if self.stopped() {
                continue;
            }
            let Ok(bytes) = response else { continue };
            if bytes.is_empty() || bytes.len() > LIMIT {
                continue;
            }
            match target {
                Target::Thumbnail(_) => cache.insert(id, bytes.into()),
                Target::Detail(slot) => {
                    let Some(slot) = slot.upgrade() else { continue };
                    let _ = slot.set(ImageSrc::Bytes {
                        id,
                        data: bytes.into(),
                    });
                }
            }
            cache.version = cache.version.wrapping_add(1);
            drop(cache);
            host.wake();
        }
    }
}

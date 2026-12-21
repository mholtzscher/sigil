//! Origin-only favicon requests. Network, disk and image validation stay on workers.
use crate::{Shell, services::Workers};
use rune::{Image, ImageCache};
use sigil_core::{Services, write_atomic};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    fs,
    io::{Cursor, Read},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use ureq::http::Uri;

const LIMIT: usize = 256 * 1024;
const DAY: Duration = Duration::from_secs(86400);
struct Entry {
    image: Option<Image>,
    expires: Instant,
}
const MAX_IN_FLIGHT: usize = 2;
const MAX_PENDING: usize = 32;

#[derive(Default)]
struct Queue {
    in_flight: usize,
    pending: VecDeque<String>,
    completed: Vec<(String, Entry)>,
}
impl Queue {
    fn finish(&mut self, origin: String, entry: Entry) -> Option<String> {
        self.completed.push((origin, entry));
        let next = self.pending.pop_front();
        if next.is_none() {
            self.in_flight -= 1;
        }
        next
    }
}
// Own the reservation before spawn: a rejected job may never run.
struct FetchGuard {
    origin: Option<String>,
    queue: Arc<Mutex<Queue>>,
    workers: Arc<Workers>,
}
impl Drop for FetchGuard {
    fn drop(&mut self) {
        let Some(origin) = self.origin.take() else {
            return;
        };
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.in_flight -= 1;
        let mut abandoned = Some(origin);
        while let Some(origin) = abandoned {
            queue.completed.push((
                origin,
                Entry {
                    image: None,
                    expires: Instant::now(),
                },
            ));
            // No remaining worker can pick up queued reservations.
            abandoned = if queue.in_flight == 0 {
                queue.pending.pop_front()
            } else {
                None
            };
        }
        drop(queue);
        self.workers.wake();
    }
}

#[derive(Default)]
pub(crate) struct Favicons {
    // None reserves a host while a request is in flight.
    entries: RefCell<HashMap<String, Option<Entry>>>,
    queue: Arc<Mutex<Queue>>,
}
impl Favicons {
    pub fn collect(&self) -> bool {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let done = &mut queue.completed;
        if done.is_empty() {
            return false;
        }
        self.entries
            .borrow_mut()
            .extend(done.drain(..).map(|(key, value)| (key, Some(value))));
        true
    }
    // Ok hands a worker its first origin. Err returns the current tile (if any).
    pub(crate) fn request(&self, origin: String) -> Result<String, Option<Image>> {
        let mut entries = self.entries.borrow_mut();
        if let Some(entry) = entries.get(&origin) {
            let Some(entry) = entry else { return Err(None) };
            if entry.expires > Instant::now() {
                return Err(entry.image.clone());
            }
        }
        entries.insert(origin.clone(), None);
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.in_flight < MAX_IN_FLIGHT {
            queue.in_flight += 1;
            return Ok(origin);
        }
        if queue.pending.len() == MAX_PENDING {
            entries.remove(&queue.pending.pop_front().unwrap());
        }
        queue.pending.push_back(origin);
        Err(None)
    }

    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        let queue = self.queue.lock().unwrap();
        (queue.in_flight, queue.pending.len())
    }

    #[cfg(test)]
    pub(crate) fn finish_miss(&self, origin: String) -> Option<String> {
        self.queue.lock().unwrap().finish(
            origin,
            Entry {
                image: None,
                expires: Instant::now() + DAY,
            },
        )
    }

    pub fn image(&self, s: &Shell, url: &str) -> Option<Image> {
        let origin = match self.request(origin(url)?) {
            Ok(origin) => origin,
            Err(image) => return image,
        };
        let lookup = s.workers.fixture.then(|| origin.clone());
        let mut guard = FetchGuard {
            origin: Some(origin),
            queue: self.queue.clone(),
            workers: s.workers.clone(),
        };
        s.workers.spawn(Box::new(move || {
            let dir = guard.workers.cache_dir().join("favicons");
            while let Some(origin) = guard.origin.as_deref() {
                let entry = if guard.workers.fixture {
                    resolve(origin, &dir, fixture)
                } else {
                    resolve_http(origin, &dir)
                };
                guard.origin = guard
                    .queue
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .finish(guard.origin.take().unwrap(), entry);
                guard.workers.wake();
            }
        }));
        if let Some(lookup) = lookup {
            self.collect();
            return self.entries.borrow().get(&lookup)?.as_ref()?.image.clone();
        }
        None
    }
}
fn fixture(url: &str, _: Duration) -> Option<Cursor<Vec<u8>>> {
    (url == "https://docs.example/favicon.ico")
        .then(|| Cursor::new(include_bytes!("../assets/fixtures/docs.png").to_vec()))
}
fn origin(url: &str) -> Option<String> {
    let uri = url.parse::<Uri>().ok()?;
    if !matches!(uri.scheme_str(), Some("https" | "http")) {
        return None;
    }
    let host = uri.authority()?.as_str();
    if host.contains('@') || host.contains('\\') || host.contains('%') {
        return None;
    }
    Some(format!("https://{}", host.to_ascii_lowercase()))
}
fn resolve_http(origin: &str, dir: &Path) -> Entry {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .max_redirects(0)
            .https_only(true)
            .build()
            .into()
    });
    resolve(origin, dir, |url, timeout| {
        let response = agent
            .get(url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
            .ok()?;
        response
            .status()
            .is_success()
            .then(|| response.into_body().into_reader())
    })
}

// Escape '%' as well as separators to keep every authority distinct.
fn cache_path(dir: &Path, origin: &str) -> std::path::PathBuf {
    let authority = origin.trim_start_matches("https://");
    let key = authority.replace('%', "%25").replace(':', "%3A");
    dir.join(format!("{key}.icon"))
}
fn resolve<R: Read>(
    origin: &str,
    dir: &Path,
    fetch: impl Fn(&str, Duration) -> Option<R>,
) -> Entry {
    let path = cache_path(dir, origin);
    let cache = ImageCache::new(Arc::new(|| {}));
    let decode = |bytes: &[u8]| {
        if bytes.is_empty() || bytes.len() > LIMIT {
            return None;
        }
        let image = cache.load_scaled_with_limits(
            bytes,
            28.,
            2.,
            rune::ImageLimits::default()
                .with_max_side(1024)
                .with_max_pixels(1024 * 1024),
        );
        image.wait().ok()?;
        Some(image)
    };
    let ttl = |ok| if ok { DAY * 30 } else { DAY };
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() <= LIMIT as u64
        && let Ok(modified) = meta.modified()
        && let Ok(age) = modified.elapsed()
        && let Some(left) = ttl(meta.len() != 0).checked_sub(age)
        && let Ok(bytes) = fs::read(&path)
    {
        let image = decode(&bytes);
        if image.is_some() || bytes.is_empty() {
            return Entry {
                image,
                expires: Instant::now() + left,
            };
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let read = |suffix: &str, limit: usize| {
        let timeout = deadline.checked_duration_since(Instant::now())?;
        let mut bytes = Vec::new();
        fetch(&format!("{origin}{suffix}"), timeout)?
            .take(limit as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    };
    let icon = |path: &str| {
        // One extra byte distinguishes an oversized icon from an exact fit.
        let bytes = read(path, LIMIT + 1)?;
        Some((decode(&bytes)?, bytes))
    };
    let result = icon("/favicon.ico").or_else(|| {
        let html = read("/", LIMIT)?;
        let head = String::from_utf8_lossy(&html);
        links(&head, origin).take(4).find_map(|path| icon(&path))
    });
    let (image, bytes) = result.map_or((None, vec![]), |(image, data)| (Some(image), data));
    let _ = write_atomic(&path, &bytes);
    Entry {
        expires: Instant::now() + ttl(image.is_some()),
        image,
    }
}

// Only extract link attributes; never follow a base tag or a redirect.
fn links<'a>(html: &'a str, origin: &'a str) -> impl Iterator<Item = String> + 'a {
    html.split('<')
        .map(str::trim_start)
        .take_while(|tag| {
            !["/head", "body"].iter().any(|prefix| {
                tag.get(..prefix.len())
                    .is_some_and(|t| t.eq_ignore_ascii_case(prefix))
            })
        })
        .filter_map(move |tag| {
            let (name, mut attrs) = tag.split_once('>')?.0.split_once(char::is_whitespace)?;
            if !name.eq_ignore_ascii_case("link") {
                return None;
            }
            let (mut icon, mut href) = (false, None);
            while !attrs.trim().is_empty() {
                attrs = attrs.trim_start();
                let end = attrs
                    .find(|c: char| c.is_whitespace() || c == '=')
                    .unwrap_or(attrs.len());
                let key = &attrs[..end];
                attrs = attrs[end..].trim_start();
                let Some(rest) = attrs.strip_prefix('=') else {
                    continue;
                };
                let rest = rest.trim_start();
                let value;
                if let Some(quote @ ('"' | '\'')) = rest.chars().next() {
                    (value, attrs) = rest[1..].split_once(quote)?;
                } else {
                    (value, attrs) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                }
                if key.eq_ignore_ascii_case("href") {
                    href = Some(value)
                }
                if key.eq_ignore_ascii_case("rel") {
                    icon = value.split_ascii_whitespace().any(|v| {
                        v.eq_ignore_ascii_case("icon") || v.eq_ignore_ascii_case("apple-touch-icon")
                    })
                }
            }
            let href = href?.trim();
            if !icon || href.is_empty() || href.contains('\\') {
                return None;
            }
            let path = if href.starts_with("//") || href.contains(':') {
                let url = if href.starts_with("//") {
                    format!("https:{href}")
                } else {
                    href.to_owned()
                };
                let uri = url.parse::<Uri>().ok()?;
                if uri.scheme_str() != Some("https")
                    || !uri.authority()?.as_str().eq_ignore_ascii_case(&origin[8..])
                {
                    return None;
                }
                uri.path_and_query()?.as_str().to_owned()
            } else {
                format!("/{}", href.trim_start_matches('/'))
            };
            Some(path.replace("&amp;", "&"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn unexpected(url: &str, _: Duration) -> Option<Cursor<Vec<u8>>> {
        panic!("unexpected request {url}")
    }
    #[test]
    fn same_origin_head_fallback_and_positive_cache() {
        let dir = tempfile::tempdir().unwrap();
        let host = origin("https://DOCS.example/private?query=secret").unwrap();
        assert!(origin("https://user@docs.example").is_none());
        assert!(origin("file:///tmp/file").is_none());
        let entry = resolve(&host, dir.path(), |url, timeout| {
            assert!(timeout <= Duration::from_secs(5));
            match url{
                "https://docs.example/favicon.ico"=>Some(b"bad icon".to_vec()),
                "https://docs.example/"=>Some(br#"<HEAD><link rel=icon href="//external.example/favicon.ico"><link rel=icon href="https://docs.example.evil/icon"><LINK HREF='logo.png' REL = 'apple-touch-icon'></head>"#.to_vec()),
                "https://docs.example/logo.png"=>Some(include_bytes!("../assets/fixtures/docs.png").to_vec()),
                _=>panic!("{url}"),
            }.map(Cursor::new)
        });
        assert!(entry.image.is_some());
        assert!(entry.expires > Instant::now() + DAY * 29);
        assert!(resolve(&host, dir.path(), unexpected).image.is_some());
        assert!(
            links("<body><link rel=icon href=/late>", &host)
                .next()
                .is_none()
        );
    }
    #[test]
    fn port_and_underscore_do_not_share_cache_entries() {
        let dir = tempfile::tempdir().unwrap();
        let port = "https://example.test:8443";
        let other = "https://example.test_8443";
        let fetch = |url: &str, _| match url {
            "https://example.test:8443/favicon.ico" => Some(Cursor::new(
                include_bytes!("../assets/fixtures/docs.png").as_slice(),
            )),
            "https://example.test_8443/favicon.ico" | "https://example.test_8443/" => None,
            _ => panic!("unexpected request {url}"),
        };
        assert!(resolve(port, dir.path(), fetch).image.is_some());
        assert!(resolve(other, dir.path(), fetch).image.is_none());
        assert!(resolve(port, dir.path(), unexpected).image.is_some());
        assert!(resolve(other, dir.path(), unexpected).image.is_none());
    }

    #[test]
    fn reads_only_the_head_prefix_of_large_pages() {
        let dir = tempfile::tempdir().unwrap();
        let entry = resolve("https://docs.example", dir.path(), |url, _| {
            let bytes = match url {
                "https://docs.example/favicon.ico" => return None,
                "https://docs.example/" => {
                    let mut page = b"<head><link rel=icon href=/logo.png></head>".to_vec();
                    page.resize(LIMIT + 1, b' ');
                    page
                }
                "https://docs.example/logo.png" => {
                    include_bytes!("../assets/fixtures/docs.png").to_vec()
                }
                _ => panic!("unexpected request {url}"),
            };
            Some(Cursor::new(bytes))
        });
        assert!(entry.image.is_some());
    }
    #[test]
    fn oversized_response_and_negative_cache_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let host = "https://docs.example";
        let entry = resolve(host, dir.path(), |url, _| {
            if url.ends_with('/') {
                return None;
            }
            // A valid PNG prefix must not turn an oversized icon into a success.
            let mut bytes = include_bytes!("../assets/fixtures/docs.png").to_vec();
            bytes.resize(LIMIT + 1, 0);
            Some(Cursor::new(bytes))
        });
        assert!(entry.image.is_none());
        assert!(entry.expires <= Instant::now() + DAY);
        assert!(resolve(host, dir.path(), unexpected).image.is_none());
        let file = fs::File::open(cache_path(dir.path(), host)).unwrap();
        file.set_modified(std::time::SystemTime::now() - DAY * 2)
            .unwrap();
        assert!(resolve(host, dir.path(), fixture).image.is_some());
    }
}

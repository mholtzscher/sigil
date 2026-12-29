use super::{Job, Settings, Snapshot};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use sigil_core::Clip;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(crate) const INCOGNITO_IMAGE_BUDGET: usize = 128 * 1024 * 1024;
pub(crate) const SEARCH_LIMIT: usize = 4 * 1024;
pub(crate) const PREVIEW_LIMIT: usize = 320;

#[derive(Clone)]
pub(super) struct Entry {
    pub id: String,
    pub(super) hash: String,
    pub kind: &'static str,
    pub clip: Arc<Clip>,
    pub deferred: bool,
    pub text_len: usize,
    pub text_truncated: bool,
    pub armored: bool,
    pub search: Arc<str>,
    pub path: Option<PathBuf>,
    pub thumbnail_path: Option<PathBuf>,
    pub thumbnail: Option<Arc<[u8]>>,
    pub image_size: u64,
    pub dimensions: Option<(u32, u32)>,
    pub used: i64,
}
pub(super) struct Store {
    db: Connection,
    images: PathBuf,
    thumbnails: PathBuf,
    pub private: bool,
    serial: i64,
    saved: Vec<Entry>,
    temporary: Vec<Entry>,
    pub(super) image_budget: usize,
}

fn regular_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn remove_image(path: &Path) {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("Clipboard image removal failed: {err}");
    }
}

fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(path)?;
    if !path.symlink_metadata()?.is_dir() {
        return Err("Expected a regular clipboard directory".into());
    }
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn private_file(path: &Path) -> std::io::Result<()> {
    if !path.symlink_metadata()?.is_file() {
        return Err(std::io::Error::other("Expected a regular clipboard file"));
    }
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn open_db(dir: &Path) -> Result<Connection> {
    let path = dir.join("history.sqlite3");
    #[cfg(unix)]
    {
        if !path.try_exists()? {
            fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)?;
        }
        private_file(&path)?;
        // SQLite creates new WAL and shared-memory files with the DB's mode.
        for name in [
            "history.sqlite3-wal",
            "history.sqlite3-shm",
            "history.sqlite3-journal",
        ] {
            let sidecar = dir.join(name);
            if sidecar.try_exists()? {
                private_file(&sidecar)?;
            }
        }
    }
    let db = Connection::open(path)?;
    db.pragma_update(None, "secure_delete", true)?;
    Ok(db)
}

fn write_image(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("png.tmp");
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.write(true).create_new(true).open(&temp)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

// Accumulate a box filter while hashing the decoded rows. Weight RGB by
// alpha so transparent pixels don't tint the thumbnail.
struct Thumbnail {
    width: u64,
    height: u64,
    bins: Vec<[u64; 5]>,
}

impl Thumbnail {
    fn new(width: u32, height: u32) -> Self {
        let longest = u64::from(width.max(height)).max(96);
        let scale = |side| ((u64::from(side) * 96 + longest / 2) / longest).max(1);
        let width = scale(width);
        let height = scale(height);
        Self {
            width,
            height,
            bins: vec![[0; 5]; (width * height) as usize],
        }
    }

    fn add_row(&mut self, rgba16: &[u8], y: u64, width: u32, height: u32) {
        let offset = (y * self.height / u64::from(height)) * self.width;
        for (x, p) in rgba16.as_chunks::<8>().0.iter().enumerate() {
            let index = offset + x as u64 * self.width / u64::from(width);
            let bin = &mut self.bins[index as usize];
            let alpha = u64::from(p[6]);
            for i in 0..3 {
                bin[i] += u64::from(p[2 * i]) * alpha;
            }
            bin[3] += alpha;
            bin[4] += 1;
        }
    }

    fn encode(self) -> Result<Arc<[u8]>> {
        let mut pixels = Vec::with_capacity(self.bins.len() * 4);
        for [r, g, b, a, count] in self.bins {
            let channel = |sum: u64| ((sum + a / 2) / a.max(1)) as u8;
            pixels.extend_from_slice(&[
                channel(r),
                channel(g),
                channel(b),
                ((a + count / 2) / count.max(1)) as u8,
            ]);
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, self.width as u32, self.height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.write_header()?.write_image_data(&pixels)?;
        }
        Ok(bytes.into())
    }
}

struct Decoded {
    hash: String,
    dimensions: (u32, u32),
    thumbnail: Arc<[u8]>,
}

pub(super) struct ThumbnailJob {
    index: usize,
    original: PathBuf,
    cached: PathBuf,
}

pub(super) enum Prepared {
    Cached,
    Generated(Arc<[u8]>),
    Invalid(Box<dyn std::error::Error>),
}

impl ThumbnailJob {
    // Permission changes must finish before stop can release the store.
    pub fn open_cache(&self) -> Result<Option<fs::File>> {
        if !self.cached.parent().is_some_and(regular_dir) {
            return Err("Invalid thumbnail directory".into());
        }
        match private_file(&self.cached) {
            Ok(()) => Ok(Some(fs::File::open(&self.cached)?)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    pub fn prepare(&self, cache: Option<fs::File>) -> Result<Prepared> {
        let Some(file) = cache else {
            return self.regenerate().map(Prepared::Generated);
        };
        // Only a completed read can establish corruption. Leave I/O failures alone.
        let mut bytes = Vec::new();
        file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
        if validate_thumbnail(&bytes).is_ok() {
            return Ok(Prepared::Cached);
        }
        Ok(match self.regenerate() {
            Ok(bytes) => Prepared::Generated(bytes),
            Err(err) => Prepared::Invalid(err),
        })
    }

    fn regenerate(&self) -> Result<Arc<[u8]>> {
        let path = &self.original;
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() > super::IMAGE_LIMIT as u64 {
            return Err("Invalid clipboard image".into());
        }
        Ok(decode_image(&fs::read(path)?)?.thumbnail)
    }
}

fn validate_thumbnail(bytes: &[u8]) -> Result<()> {
    if bytes.len() > 64 * 1024 {
        return Err("Invalid thumbnail file".into());
    }
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info()?;
    let info = reader.info();
    if info.width.max(info.height) > 96
        || info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Eight
    {
        return Err("Unexpected thumbnail format".into());
    }
    let mut pixels = [0; 96 * 96 * 4];
    reader.next_frame(&mut pixels)?;
    reader.finish()?;
    Ok(())
}

fn decode_image(bytes: &[u8]) -> Result<Decoded> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info()?;
    let (width, height) = reader.info().size();
    let (color, depth) = reader.output_color_type();
    let mut digest = Sha256::new();
    // A non-UTF8 discriminator keeps binary identities distinct from exact text.
    digest.update(b"\xffimage\0");
    digest.update(width.to_be_bytes());
    digest.update(height.to_be_bytes());

    // Normalize to RGBA16, retaining low bits and treating e.g. 8-bit 0xab
    // and 16-bit 0xabab as the same sample.
    let mut thumbnail = Thumbnail::new(width, height);
    let mut y = 0;
    let mut rgba = Vec::new();
    let mut hash_row = |row: &[u8]| -> Result<()> {
        rgba.clear();
        let stride = if depth == png::BitDepth::Sixteen {
            2
        } else {
            1
        };
        for pixel in row.chunks_exact(color.samples() * stride) {
            let sample = |i: usize| {
                if stride == 1 {
                    [pixel[i]; 2]
                } else {
                    [pixel[2 * i], pixel[2 * i + 1]]
                }
            };
            let v = sample(0);
            let opaque = [255; 2];
            let channels = match color {
                png::ColorType::Rgba => [v, sample(1), sample(2), sample(3)],
                png::ColorType::Rgb => [v, sample(1), sample(2), opaque],
                png::ColorType::Grayscale => [v, v, v, opaque],
                png::ColorType::GrayscaleAlpha => [v, v, v, sample(1)],
                png::ColorType::Indexed => return Err("Unexpanded PNG palette".into()),
            };
            rgba.extend_from_slice(channels.as_flattened());
        }
        thumbnail.add_row(&rgba, y, width, height);
        y += 1;
        digest.update(&rgba);
        Ok(())
    };
    if reader.info().interlaced {
        // Adam7 needs a full frame for row ordering. Bound decompression memory.
        let size = reader
            .output_buffer_size()
            .filter(|&n| n <= 256 * 1024 * 1024)
            .ok_or("Interlaced PNG decoded size exceeds limit")?;
        let mut buf = vec![0; size];
        let info = reader.next_frame(&mut buf)?;
        for row in buf[..info.buffer_size()].chunks_exact(info.line_size) {
            hash_row(row)?;
        }
    } else {
        while let Some(row) = reader.next_row()? {
            hash_row(row.data())?;
        }
    }
    reader.finish()?;
    Ok(Decoded {
        hash: format!("{:x}", digest.finalize()),
        dimensions: (width, height),
        thumbnail: thumbnail.encode()?,
    })
}

// Build once on the worker; snapshots share the resulting allocation.
fn search_text(clip: &Clip) -> Arc<str> {
    const LIMIT: usize = SEARCH_LIMIT;
    let mut text = String::new();
    let fields = clip
        .url
        .iter()
        .map(|s| std::borrow::Cow::Borrowed(s.as_str()))
        .chain(
            clip.files
                .iter()
                .filter_map(|p| p.file_name())
                .map(|n| n.to_string_lossy()),
        )
        .chain(
            clip.text
                .iter()
                .map(|s| std::borrow::Cow::Borrowed(s.as_str())),
        );
    for field in fields {
        if !text.is_empty() {
            text.push('\n');
        }
        let remaining = LIMIT - text.len();
        text.push_str(&field[..field.floor_char_boundary(remaining)]);
        if field.len() >= remaining {
            break;
        }
    }
    let mut lower = text.to_lowercase();
    lower.truncate(lower.floor_char_boundary(LIMIT));
    lower.into()
}

pub(super) fn message_source(clip: &Clip) -> Option<&str> {
    clip.text
        .as_deref()
        .filter(|text| !text.is_empty())
        .or_else(|| clip.url.as_deref().filter(|url| !url.is_empty()))
}
fn classify_armored(kind: &str, clip: &Clip) -> bool {
    matches!(kind, "text" | "url") && message_source(clip).is_some_and(sigil_message::is_armored)
}
impl Entry {
    fn compact(&mut self) {
        let clip = Arc::make_mut(&mut self.clip);
        self.deferred = clip.html.take().is_some();
        if let Some(text) = &mut clip.text
            && text.len() > PREVIEW_LIMIT
        {
            // Keep enough for the 80-character title even after leading whitespace.
            let title = text.trim_start();
            *text = title[..title.floor_char_boundary(PREVIEW_LIMIT)].to_owned();
            self.text_truncated = true;
            self.deferred = true;
        }
    }

    fn capture(clip: Clip, now: i64) -> Result<Option<Self>> {
        let mut thumbnail = None;
        let mut dimensions = None;
        let (kind, hash) = if let Some(bytes) = &clip.image_png {
            let image = decode_image(bytes)?;
            dimensions = Some(image.dimensions);
            thumbnail = Some(image.thumbnail);
            ("image", image.hash)
        } else if !clip.files.is_empty() {
            let mut digest = Sha256::new();
            digest.update(b"\xfffiles\0");
            for path in &clip.files {
                digest.update(path.as_os_str().as_encoded_bytes());
                digest.update([0]);
            }
            ("files", format!("{:x}", digest.finalize()))
        } else if let Some(url) = clip.url.as_ref().filter(|u| !u.is_empty()) {
            (
                "url",
                format!(
                    "{:x}",
                    Sha256::digest([b"\xffurl\0", url.as_bytes()].concat())
                ),
            )
        } else if let Some(text) = clip.text.as_ref().filter(|t| !t.is_empty()) {
            ("text", format!("{:x}", Sha256::digest(text)))
        } else {
            return Ok(None);
        };
        let armored = classify_armored(kind, &clip);
        Ok(Some(Self {
            id: String::new(),
            hash,
            kind,
            image_size: clip
                .image_png
                .as_ref()
                .map_or(0, |bytes| bytes.len() as u64),
            deferred: false,
            text_len: clip.text.as_ref().map_or(0, String::len),
            text_truncated: false,
            armored,
            search: search_text(&clip),
            clip: Arc::new(clip),
            dimensions,
            thumbnail,
            path: None,
            thumbnail_path: None,
            used: now,
        }))
    }
}

impl Store {
    pub fn thumbnail_jobs(&self) -> Vec<ThumbnailJob> {
        if !regular_dir(&self.thumbnails) {
            return vec![];
        }
        self.saved
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, entry)| entry.thumbnail_path.is_none())
            .filter_map(|(index, entry)| {
                Some(ThumbnailJob {
                    index,
                    original: entry.path.clone()?,
                    cached: self.thumbnails.join(format!("{}.png", entry.hash)),
                })
            })
            .collect()
    }

    pub fn reindex(&self, pending: &mut Vec<ThumbnailJob>) {
        let positions: std::collections::HashMap<_, _> = self
            .saved
            .iter()
            .enumerate()
            .filter_map(|(i, e)| Some((e.path.as_ref()?, i)))
            .collect();
        pending.retain_mut(|job| {
            let Some(&index) = positions.get(&job.original) else {
                return false;
            };
            job.index = index;
            true
        });
    }

    pub fn install_thumbnail(&mut self, job: ThumbnailJob, prepared: Prepared) -> Result<()> {
        let Some(entry) = self
            .saved
            .get_mut(job.index)
            .filter(|entry| entry.path.as_ref() == Some(&job.original))
        else {
            return Ok(());
        };
        if !regular_dir(&self.thumbnails) {
            return Err("Invalid thumbnail directory".into());
        }
        match prepared {
            Prepared::Cached => {
                if !job.cached.symlink_metadata()?.is_file() {
                    return Err("Invalid thumbnail file".into());
                }
            }
            Prepared::Generated(bytes) => write_image(&job.cached, &bytes)?,
            Prepared::Invalid(err) => {
                remove_image(&job.cached);
                return Err(err);
            }
        }
        entry.thumbnail_path = Some(job.cached);
        Ok(())
    }
    pub fn open(dir: PathBuf, settings: &Settings, now: i64) -> Result<Self> {
        let images = dir.join("images");
        let thumbnails = dir.join("thumbnails");
        private_dir(&dir)?;
        private_dir(&images)?;

        let db = open_db(&dir)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => db.execute_batch(
                "BEGIN;
                CREATE TABLE history(id INTEGER PRIMARY KEY AUTOINCREMENT, hash TEXT UNIQUE NOT NULL,
                    kind TEXT NOT NULL, text TEXT, html TEXT, url TEXT, files TEXT NOT NULL,
                    image_file TEXT, source_app TEXT, created_at INTEGER NOT NULL, last_used_at INTEGER NOT NULL,
                    sequence INTEGER NOT NULL,width INTEGER,height INTEGER);
                CREATE TABLE settings(incognito INTEGER NOT NULL);
                INSERT INTO settings VALUES(0);
                PRAGMA user_version=1; COMMIT;",
            )?,
            1 => (),
            _ => return Err("Unsupported clipboard schema".into()),
        }
        let private = db.query_row("SELECT incognito FROM settings", [], |r| r.get(0))?;
        let mut store = Self {
            db,
            images,
            thumbnails,
            private,
            serial: 0,
            saved: vec![],
            temporary: vec![],
            image_budget: INCOGNITO_IMAGE_BUDGET,
        };
        store.load()?;
        store.prune(settings, now)?;
        Ok(store)
    }

    fn load(&mut self) -> Result<()> {
        let mut stmt = self.db.prepare(
            "SELECT id,hash,kind,text,html IS NOT NULL,url,files,source_app,last_used_at,sequence,width,height
            FROM history ORDER BY last_used_at DESC,sequence DESC",
        )?;
        let mut invalid = Vec::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let hash: String = row.get(1)?;
            let kind = match row.get::<_, String>(2)?.as_str() {
                "text" => "text",
                "files" => "files",
                "url" => "url",
                "image" => "image",
                _ => {
                    invalid.push(row.get::<_, i64>(0)?);
                    continue;
                }
            };
            let clip = Clip {
                text: row.get(3)?,
                url: row.get(5)?,
                files: serde_json::from_str(&row.get::<_, String>(6)?)?,
                source_app: row.get(7)?,
                ..Default::default()
            };
            let mut path = None;
            let mut image_size = 0;
            let mut dimensions = None;
            if kind == "image" {
                if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    invalid.push(row.get::<_, i64>(0)?);
                    continue;
                }
                let file = self.images.join(format!("{hash}.png"));
                if !file.try_exists()? {
                    invalid.push(row.get::<_, i64>(0)?);
                    continue;
                }
                private_file(&file)?;
                image_size = fs::metadata(&file)?.len();
                if image_size > super::IMAGE_LIMIT as u64 {
                    invalid.push(row.get::<_, i64>(0)?);
                    continue;
                }
                path = Some(file);
                dimensions = Some((row.get(10)?, row.get(11)?));
            }
            self.serial = self.serial.max(row.get(9)?);
            let armored = classify_armored(kind, &clip);
            let mut entry = Entry {
                id: row.get::<_, i64>(0)?.to_string(),
                hash,
                kind,
                deferred: false,
                text_len: clip.text.as_ref().map_or(0, String::len),
                text_truncated: false,
                armored,
                search: search_text(&clip),
                clip: Arc::new(clip),
                path,
                thumbnail_path: None,
                thumbnail: None,
                image_size,
                dimensions,
                used: row.get(8)?,
            };
            entry.compact();
            entry.deferred |= row.get::<_, bool>(4)?;
            self.saved.push(entry);
        }
        for id in invalid {
            self.db.execute("DELETE FROM history WHERE id=?", [id])?;
        }
        let retained: std::collections::HashSet<_> = self
            .saved
            .iter()
            .filter_map(|e| e.path.as_ref()?.file_name())
            .collect();
        let cleanup = |dir: &Path| -> std::io::Result<()> {
            let mut result = Ok(());
            for file in fs::read_dir(dir)? {
                let file = file?;
                let path = file.path();
                if (path.to_string_lossy().ends_with(".png.tmp")
                    || path.extension().is_some_and(|ext| ext == "png")
                        && !retained.contains(file.file_name().as_os_str()))
                    && let Err(err) = fs::remove_file(path)
                {
                    result = Err(err);
                }
            }
            result
        };
        cleanup(&self.images)?;
        if private_dir(&self.thumbnails).is_ok()
            && let Err(err) = cleanup(&self.thumbnails)
        {
            eprintln!("Clipboard thumbnail cleanup failed: {err}");
        }
        Ok(())
    }

    pub fn detail_text(&self, id: &str) -> Option<String> {
        self.db
            .query_row("SELECT text FROM history WHERE id=?", [id], |row| {
                row.get(0)
            })
            .ok()
    }

    pub fn restore(&self, id: &str, clip: &mut Clip) -> Result<()> {
        self.db
            .query_row("SELECT text,html FROM history WHERE id=?", [id], |row| {
                clip.text = row.get(0)?;
                clip.html = row
                    .get::<_, Option<String>>(1)?
                    .filter(|h| h.len() <= super::TEXT_LIMIT);
                Ok(())
            })?;
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        Arc::new(self.temporary.iter().chain(&self.saved).cloned().collect())
    }

    pub fn update(&mut self, job: Job, settings: &Settings) -> Result<()> {
        self.serial += 1;
        match job {
            Job::Start => (),
            Job::Prune(now) => self.prune(settings, now)?,
            Job::Toggle(on) => {
                self.private = on;
                if !on {
                    self.temporary.clear()
                }
                self.db.execute("UPDATE settings SET incognito=?", [on])?;
            }
            Job::Capture(clip, now) => {
                let Some(mut entry) = Entry::capture(clip, now)? else {
                    return Ok(());
                };
                if let Some(index) = self.active().iter().position(|e| e.hash == entry.hash) {
                    self.bump(index, now)?;
                } else if self.private {
                    entry.id = format!("i{}", self.serial);
                    place(&mut self.temporary, entry);
                } else {
                    self.insert(entry)?;
                }
                self.prune(settings, now)?;
            }
            Job::Bump(id, now) => {
                if let Some(index) = self.active().iter().position(|e| e.id == id) {
                    self.bump(index, now)?;
                }
            }
            Job::Delete(id) => {
                self.temporary.retain(|e| e.id != id);
                if let Some(i) = self.saved.iter().position(|e| e.id == id) {
                    self.remove(i..i + 1)?
                }
            }
            Job::Clear => {
                self.temporary.clear();
                self.remove(0..self.saved.len())?;
            }
        }
        Ok(())
    }

    fn insert(&mut self, mut entry: Entry) -> Result<()> {
        let c = Arc::make_mut(&mut entry.clip);
        let files = serde_json::to_string(&c.files)?;
        let name = c.image_png.as_ref().map(|_| format!("{}.png", entry.hash));
        if let (Some(name), Some(bytes)) = (&name, c.image_png.take()) {
            let path = self.images.join(name);
            write_image(&path, &bytes)?;
            entry.path = Some(path);
        }
        // v1 schema keeps created_at; fresh captures bind capture time for both.
        let result = self.db.execute(
            "INSERT INTO history(hash,kind,text,html,url,files,image_file,source_app,
                created_at,last_used_at,sequence,width,height)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,?10,?11,?12)",
            params![
                entry.hash,
                entry.kind,
                c.text,
                c.html,
                c.url,
                files,
                name,
                c.source_app,
                entry.used,
                self.serial,
                entry.dimensions.map(|d| d.0),
                entry.dimensions.map(|d| d.1)
            ],
        );
        if let Err(err) = result {
            if let Some(path) = entry.path {
                let _ = fs::remove_file(path);
            }
            return Err(err.into());
        }
        entry.id = self.db.last_insert_rowid().to_string();
        if let (Some(name), Some(bytes)) = (name, entry.thumbnail.take())
            && private_dir(&self.thumbnails).is_ok()
        {
            let target = self.thumbnails.join(name);
            if write_image(&target, &bytes).is_ok() {
                entry.thumbnail_path = Some(target);
            }
        }
        entry.compact();
        place(&mut self.saved, entry);
        Ok(())
    }
    fn prune(&mut self, settings: &Settings, now: i64) -> Result<()> {
        let cutoff = now.saturating_sub(i64::from(settings.max_age_days) * 86400);
        let limit = settings
            .max_entries
            .filter(|&n| n != 0)
            .map_or(usize::MAX, |n| n as usize);
        let keep = |entries: &[Entry]| entries.partition_point(|e| e.used >= cutoff).min(limit);
        self.temporary.truncate(keep(&self.temporary));
        // Newest first. Once an image overflows, all older images must go too.
        let mut bytes = 0;
        self.temporary.retain(|entry| {
            let Some(png) = &entry.clip.image_png else {
                return true;
            };
            bytes += png.len();
            bytes <= self.image_budget
        });
        self.remove(keep(&self.saved)..self.saved.len())
    }

    fn active(&self) -> &[Entry] {
        if self.private {
            &self.temporary
        } else {
            &self.saved
        }
    }

    fn bump(&mut self, index: usize, now: i64) -> Result<()> {
        // A saved-image read can finish after a newer capture of the same pixels.
        if now < self.active()[index].used {
            return Ok(());
        }
        let entries = if self.private {
            &mut self.temporary
        } else {
            self.db.execute(
                "UPDATE history SET last_used_at=?,sequence=? WHERE id=?",
                params![now, self.serial, self.saved[index].id],
            )?;
            &mut self.saved
        };
        let mut entry = entries.remove(index);
        entry.used = now;
        place(entries, entry);
        Ok(())
    }
    fn remove(&mut self, range: std::ops::Range<usize>) -> Result<()> {
        if range.is_empty() {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        for e in &self.saved[range.clone()] {
            tx.execute("DELETE FROM history WHERE id=?", [&e.id])?;
        }
        tx.commit()?;
        for e in self.saved.drain(range) {
            if let Some(original) = e.path {
                remove_image(&original);
                if regular_dir(&self.thumbnails) {
                    remove_image(&self.thumbnails.join(format!("{}.png", e.hash)));
                }
            }
        }
        Ok(())
    }
}
fn place(entries: &mut Vec<Entry>, entry: Entry) {
    entries.insert(entries.partition_point(|e| e.used > entry.used), entry);
}

#[cfg(test)]
#[test]
fn blocked_thumbnail_does_not_hide_saved_history() {
    let dir = crate::test_support::test_dir();
    let settings = Settings::default();
    let open = || Store::open(dir.path().into(), &settings, 1).unwrap();
    let mut store = open();
    store
        .update(
            Job::Capture(crate::view_props::image(128, 42, false), 1),
            &settings,
        )
        .unwrap();
    let thumbnail = store.saved[0].thumbnail_path.clone().unwrap();
    let original = store.saved[0].path.clone();
    drop(store);
    fs::remove_file(&thumbnail).unwrap();
    fs::create_dir(&thumbnail).unwrap();
    let reopened = open();
    assert_eq!(reopened.saved[0].path, original);
    assert!(reopened.saved[0].thumbnail_path.is_none());
}

#[cfg(test)]
#[test]
fn secure_delete_is_enabled_on_history_connection() {
    let dir = crate::test_support::test_dir();
    let db = open_db(dir.path()).unwrap();
    let enabled: i64 = db
        .query_row("PRAGMA secure_delete", [], |row| row.get(0))
        .unwrap();
    assert_eq!(enabled, 1);
}

#[cfg(all(test, unix))]
#[test]
fn removal_skips_thumbnail_directory_replaced_by_symlink() {
    let dir = crate::test_support::test_dir();
    let settings = Settings::default();
    let mut store = Store::open(dir.path().into(), &settings, 1).unwrap();
    store
        .update(
            Job::Capture(crate::view_props::image(128, 42, false), 1),
            &settings,
        )
        .unwrap();
    let thumbnail = store.saved[0].thumbnail_path.clone().unwrap();
    let moved = dir.path().join("moved");
    fs::rename(&store.thumbnails, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &store.thumbnails).unwrap();
    store.update(Job::Clear, &settings).unwrap();
    assert!(thumbnail.is_file());
}

#[cfg(test)]
fn cached_job() -> (tempfile::TempDir, Store, ThumbnailJob) {
    let dir = crate::test_support::test_dir();
    let settings = Settings::default();
    let open = || Store::open(dir.path().into(), &settings, 1).unwrap();
    let mut store = open();
    store
        .update(
            Job::Capture(crate::view_props::image(97, 2, false), 1),
            &settings,
        )
        .unwrap();
    drop(store);
    let store = open();
    let job = store.thumbnail_jobs().pop().unwrap();
    fs::write(&job.original, b"broken original").unwrap();
    (dir, store, job)
}

#[cfg(all(test, unix))]
#[test]
fn backfill_permission_repair() {
    let (_dir, mut store, job) = cached_job();
    let cache = job.cached.clone();
    let valid = fs::read(&cache).unwrap();
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o000)).unwrap();
    let prepared = job.open_cache().and_then(|file| job.prepare(file));
    let result = prepared.and_then(|ready| store.install_thumbnail(job, ready));
    assert!(cache.exists(), "valid mode 000 preview was deleted");
    result.unwrap();
    assert_eq!(
        fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read(&cache).unwrap(), valid);
    assert_eq!(store.saved[0].thumbnail_path.as_ref(), Some(&cache));
}

#[cfg(test)]
#[test]
fn backfill_unavailable_directory() {
    let (dir, mut store, job) = cached_job();
    let cache = job.cached.clone();
    let valid = fs::read(&cache).unwrap();
    let moved = dir.path().join("moved");
    fs::rename(&store.thumbnails, &moved).unwrap();
    let prepared = job.open_cache().and_then(|file| job.prepare(file));
    fs::rename(&moved, &store.thumbnails).unwrap();
    assert!(
        prepared
            .and_then(|ready| store.install_thumbnail(job, ready))
            .is_err()
    );
    assert!(cache.exists(), "unvalidated restored preview was deleted");
    assert_eq!(fs::read(&cache).unwrap(), valid);
    assert!(store.saved[0].thumbnail_path.is_none());
}

#[cfg(test)]
#[test]
fn expired_images_are_pruned_before_backfill() {
    let (dir, store, job) = cached_job();
    drop(store);
    let reopened = Store::open(dir.path().into(), &Settings::default(), 31 * 86400).unwrap();
    assert!(reopened.snapshot().is_empty());
    assert!(reopened.thumbnail_jobs().is_empty());
    assert!(!job.original.exists());
    assert!(!job.cached.exists());
}

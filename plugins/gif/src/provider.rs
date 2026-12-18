//! Blocking provider API. Calls run on launcher workers.
use super::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

/// One result with the preferred media URLs already selected.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GifItem {
    /// Stable Klipy identifier.
    pub slug: String,
    /// Human-readable description.
    pub title: String,
    /// Small animated GIF or WebP URL.
    pub preview: String,
    /// Larger animated GIF URL, also used for the clipboard.
    pub gif: String,
}

/// One page of up to 24 results.
#[derive(Clone, Debug, Default)]
pub struct Page {
    /// Ranked results.
    pub items: Vec<GifItem>,
    /// Whether another page can be requested.
    pub has_next: bool,
}

/// Blocking GIF source. Errors must be safe to display.
pub trait Provider: Send + Sync {
    /// Search by keyword; pages start at one.
    fn search(&self, query: &str, page: u32, customer_id: &str) -> Result<Page, String>;
    /// Trending GIFs; pages start at one.
    fn trending(&self, page: u32, customer_id: &str) -> Result<Page, String>;
    /// Download encoded media up to the given byte limit.
    fn fetch(&self, url: &str, limit: usize) -> Result<Vec<u8>, String>;
}

pub(super) struct Klipy {
    agent: ureq::Agent,
    settings: Settings,
}

const ERROR: &str = "Klipy request failed";
fn encode(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

fn request_url(
    settings: &Settings,
    q: Option<&str>,
    page: u32,
    id: &str,
) -> Result<String, String> {
    let key = encode(settings.api_key.as_deref().ok_or(ERROR)?);
    let endpoint = if q.is_some() { "search" } else { "trending" };
    let mut url = format!(
        "https://api.klipy.com/api/v1/{key}/gifs/{endpoint}?page={page}&per_page=24&customer_id={}",
        encode(id)
    );
    if let Some(locale) = &settings.locale {
        url.push_str(&format!("&locale={}", encode(locale)))
    }
    if let Some(q) = q {
        let filter = match settings.content_filter {
            ContentFilter::Off => "off",
            ContentFilter::Low => "low",
            ContentFilter::Medium => "medium",
            ContentFilter::High => "high",
        };
        url.push_str(&format!("&q={}&content_filter={filter}", encode(q)));
    }
    Ok(url)
}

impl Klipy {
    pub(super) fn new(settings: Settings) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .https_only(true)
            .build()
            .into();
        Self { agent, settings }
    }
    fn page(&self, q: Option<&str>, page: u32, id: &str) -> Result<Page, String> {
        let url = request_url(&self.settings, q, page, id)?;
        parse(&self.fetch(&url, 4 * MIB)?)
    }
}
impl Provider for Klipy {
    fn search(&self, q: &str, page: u32, id: &str) -> Result<Page, String> {
        self.page(Some(q), page, id)
    }
    fn trending(&self, page: u32, id: &str) -> Result<Page, String> {
        self.page(None, page, id)
    }
    fn fetch(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        let mut response = self.agent.get(url).call().map_err(|err| match err {
            ureq::Error::StatusCode(code) => format!("{ERROR} ({code})"),
            _ => ERROR.to_owned(),
        })?;
        response
            .body_mut()
            .with_config()
            .limit(limit as u64)
            .read_to_vec()
            .map_err(|_| ERROR.into())
    }
}

fn parse(bytes: &[u8]) -> Result<Page, String> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| ERROR)?;
    let data = &root["data"];
    let items = data["data"]
        .as_array()
        .ok_or(ERROR)?
        .iter()
        .filter_map(|v| {
            let slug = v["slug"].as_str().filter(|s| !s.is_empty())?;
            let variant = |size: &str, format: &str| {
                let file = &v["file"][size][format];
                let url = file["url"].as_str().filter(|u| u.starts_with("https://"))?;
                Some((file["size"].as_u64().unwrap_or(u64::MAX), url))
            };
            let (_, gif) = ["hd", "md", "sm", "xs"].into_iter().find_map(|s| {
                variant(s, "gif")
                    .filter(|(n, _)| (s != "hd" && *n == u64::MAX) || *n <= LIMIT as u64)
            })?;
            let preview = ["xs", "sm"]
                .into_iter()
                .flat_map(|s| [variant(s, "gif"), variant(s, "webp")])
                .flatten()
                .min_by_key(|v| v.0)
                .map_or(gif, |v| v.1);
            Some(GifItem {
                slug: slug.into(),
                title: v["title"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .unwrap_or(slug)
                    .into(),
                preview: preview.into(),
                gif: gif.into(),
            })
        })
        .collect();
    Ok(Page {
        items,
        has_next: data["has_next"].as_bool().unwrap_or(false),
    })
}
#[cfg(test)]
#[test]
fn sparse_response() {
    let data=br#"{"data":{"has_next":true,"data":[{},{"slug":"a","file":{"sm":{"gif":{"url":"https://full","size":44}},"xs":{"webp":{"url":"https://tiny","size":10}}}}]}}"#;
    let p = parse(data).unwrap();
    assert!(p.has_next);
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.items[0].preview, "https://tiny");
    assert_eq!(p.items[0].gif, "https://full");
}

#[cfg(test)]
#[test]
fn search_and_trending_urls_are_encoded() {
    let settings = Settings {
        api_key: Some("a/b?#%".into()),
        locale: Some("fr".into()),
        content_filter: ContentFilter::High,
        ..Settings::default()
    };
    assert_eq!(
        request_url(&settings, Some("café &+?/#"), 3, "id&1").unwrap(),
        "https://api.klipy.com/api/v1/a%2Fb%3F%23%25/gifs/search?page=3&per_page=24&customer_id=id%261&locale=fr&q=caf%C3%A9%20%26%2B%3F%2F%23&content_filter=high"
    );
    assert_eq!(
        request_url(&settings, None, 2, "id&2").unwrap(),
        "https://api.klipy.com/api/v1/a%2Fb%3F%23%25/gifs/trending?page=2&per_page=24&customer_id=id%262&locale=fr"
    );
}

#[cfg(test)]
#[test]
fn clipboard_prefers_declared_bounded_hd_then_md_sm_xs() {
    use serde_json::json;
    let mut file = json!({
        "hd":{"gif":{"url":"https://hd","size":LIMIT}},
        "md":{"gif":{"url":"https://md"}},
        "sm":{"gif":{"url":"https://sm"}},
        "xs":{"gif":{"url":"https://xs"}}
    });
    let chosen = |file: &Value| {
        let data = json!({"data":{"data":[{"slug":"x","file":file}]}});
        parse(&serde_json::to_vec(&data).unwrap())
            .unwrap()
            .items
            .remove(0)
            .gif
    };
    assert_eq!(chosen(&file), "https://hd");
    file["hd"]["gif"]["size"] = json!(LIMIT + 1);
    assert_eq!(chosen(&file), "https://md");
    file["hd"]["gif"]["size"] = Value::Null;
    assert_eq!(chosen(&file), "https://md");
    file["md"] = Value::Null;
    assert_eq!(chosen(&file), "https://sm");
    file["sm"] = Value::Null;
    assert_eq!(chosen(&file), "https://xs");
}

#[cfg(test)]
mod props {
    use super::{LIMIT, Value, parse};
    #[tear_pbt::test]
    fn provider_variants() {
        use serde_json::json;
        use tear_pbt::prelude::*;
        let leaf = gens::one_of([
            gens::string_of(gens::char(), 0..=16).map(Value::String),
            gens::constant_from([
                json!(null),
                json!(false),
                json!(true),
                json!(0),
                json!(-1.5),
                json!("https://example"),
            ]),
        ]);
        let arbitrary = gens::recursive_with_depth(leaf, 4, |inner| {
            let key =
                gens::constant_from(["data", "slug", "file", "sm", "size", "title", "gif", "url"]);
            gens::one_of([
                gens::vec(inner.clone(), 0..=4).map(Value::Array),
                gens::vec(gens::tuple((key, inner)), 0..=4).map(|pairs| {
                    Value::Object(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
                }),
            ])
        });
        let cases = (
            arbitrary,
            gens::usize_range(0..=4),
            gens::usize_range(0..=3),
            gens::bool(),
        );
        property(cases, |cx, (noise, tier, smallest, next)| {
            let _ = parse(&serde_json::to_vec(&noise).unwrap());
            let mut file = json!({});
            for (i, name) in ["hd", "md", "sm", "xs"].into_iter().enumerate() {
                let size = if i < tier { LIMIT + 1 } else { LIMIT };
                file[name]["gif"] = json!({"url":format!("https://{name}"),"size":size});
            }
            if tier == 1 && next {
                file["hd"]["gif"]["size"] = Value::Null;
            }
            let candidates = [("xs", "gif"), ("xs", "webp"), ("sm", "gif"), ("sm", "webp")];
            for (i, (size, format)) in candidates.into_iter().enumerate() {
                let bytes = if i == smallest { 1 } else { 2 };
                file[size][format] = json!({"url":format!("https://{size}-{format}"),"size":bytes});
            }
            let root = json!({"data":{"has_next":next,"data":[noise,{"slug":"x","file":file}]}});
            let page = parse(&serde_json::to_vec(&root).unwrap()).unwrap();
            assert_eq!(page.has_next, next);
            let row = page.items.last().unwrap();
            let (size, format) = candidates[smallest];
            assert_eq!(row.preview, format!("https://{size}-{format}"));
            assert_eq!(row.title, "x");
            assert_eq!(
                row.gif,
                ["https://hd", "https://md", "https://sm-gif"][tier.min(2)]
            );
            cx.collect(&row.gif);
            for (i, name) in ["hd", "md", "sm", "xs"].into_iter().enumerate() {
                if i < tier {
                    file[name]["gif"] = Value::Null;
                }
            }
            let root = json!({"data":{"data":[{"slug":"x","file":file}]}});
            let page = parse(&serde_json::to_vec(&root).unwrap()).unwrap();
            assert_eq!(
                page.items.first().map(|r| r.gif.as_str()),
                [
                    "https://hd",
                    "https://md",
                    "https://sm-gif",
                    "https://xs-gif"
                ]
                .get(tier)
                .copied()
            );
        })
        .check();
    }
}

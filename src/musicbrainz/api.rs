//! Public requests only. Redirects are followed by hand so the destination is checked before each hop.
use super::*;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use url::Url;

static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
static CACHE: LazyLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = LazyLock::new(Default::default);
pub type Cancel = Arc<AtomicBool>;
pub fn active(stop: &Cancel) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) { Err("Cancelled".into()) } else { Ok(()) }
}
fn pause(stop: &Cancel, d: Duration) -> Result<(), String> {
    let end = Instant::now() + d;
    while end > Instant::now() {
        active(stop)?;
        std::thread::sleep((end - Instant::now()).min(Duration::from_millis(50)));
    }
    active(stop)
}
fn reserve(next: &mut Option<Instant>, now: Instant) -> Option<Duration> {
    if let Some(t) = *next
        && t > now
    {
        return Some(t - now);
    }
    *next = Some(now + Duration::from_millis(1100));
    None
}
pub fn gate(stop: &Cancel) -> Result<(), String> {
    loop {
        active(stop)?;
        let wait = reserve(&mut NEXT.lock().unwrap(), Instant::now());
        match wait {
            Some(d) => pause(stop, d)?,
            None => return Ok(()),
        }
    }
}
pub fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(18)))
        .user_agent(concat!("Odeion/", env!("CARGO_PKG_VERSION"), " (https://github.com/timvancann/odeion)"))
        .build()
        .into()
}
fn trusted(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .host_str()
            .is_some_and(|h| matches!(h, "coverartarchive.org" | "archive.org") || h.ends_with(".archive.org"))
}
fn fetch(url: &str, art: bool, stop: &Cancel) -> Result<Arc<Vec<u8>>, String> {
    active(stop)?;
    if let Some(bytes) = CACHE.lock().unwrap().get(url) {
        return Ok(bytes.clone());
    }
    let mut target = Url::parse(url).map_err(|_| "Invalid address")?;
    let agent = client();
    let mut retries = 0;
    for _ in 0..8 {
        if art && !trusted(&target) {
            return Err("Untrusted artwork address".into());
        }
        gate(stop)?;
        let mut r = match agent.get(target.as_str()).call() {
            Ok(r) => r,
            Err(ureq::Error::Timeout(_) | ureq::Error::Io(_)) if retries < 2 => {
                retries += 1;
                pause(stop, Duration::from_secs(1 << retries))?;
                continue;
            }
            Err(_) => return Err("Can't reach service. Check your connection.".into()),
        };
        let status = r.status().as_u16();
        match status {
            200 => {
                let bytes = Arc::new(
                    r.body_mut()
                        .with_config()
                        .limit(if art { 16 << 20 } else { 6 << 20 })
                        .read_to_vec()
                        .map_err(|_| "Incomplete or oversized response")?,
                );
                let mut cache = CACHE.lock().unwrap();
                if cache.values().map(|b| b.len()).sum::<usize>() + bytes.len() > 32 << 20 {
                    cache.clear()
                }
                cache.insert(url.into(), bytes.clone());
                return Ok(bytes);
            }
            301 | 302 | 303 | 307 | 308 if art => {
                let location =
                    r.headers().get("location").and_then(|v| v.to_str().ok()).ok_or("Missing artwork redirect")?;
                target = target.join(location).map_err(|_| "Invalid redirect")?;
            }
            429 | 500 | 502 | 503 | 504 => {
                retries += 1;
                let seconds = r
                    .headers()
                    .get("retry-after")
                    .map(|v| v.to_str().ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(61))
                    .unwrap_or(1 << retries);
                if retries > 2 || seconds > 60 {
                    return Err("Service busy. Try again later.".into());
                }
                let delay = Duration::from_secs(seconds.max(1 << retries));
                let mut next = NEXT.lock().unwrap();
                *next = Some(Instant::now() + delay);
                drop(next);
                pause(stop, delay)?;
            }
            404 if art => return Err("No cover here. Back to keep reviewing metadata.".into()),
            404 => return Err("No match for this ID".into()),
            _ => return Err(format!("Service returned HTTP {status}")),
        }
    }
    Err("Too many redirects".into())
}
fn json(url: &str, art: bool, stop: &Cancel) -> Result<Value, String> {
    serde_json::from_slice(&fetch(url, art, stop)?).map_err(|_| "Invalid service response".into())
}
pub fn cover(id: Uuid, group: bool, stop: &Cancel) -> Result<Art, String> {
    let kind = if group { "release-group" } else { "release" };
    let data = json(&format!("https://coverartarchive.org/{kind}/{id}"), true, stop)?;
    let front = data["images"]
        .as_array()
        .and_then(|a| a.iter().find(|i| i["approved"] == true && i["front"] == true))
        .ok_or("No approved front cover")?;
    let url = front["thumbnails"]["1200"].as_str().or(front["image"].as_str()).ok_or("Missing cover address")?;
    let url = url.strip_prefix("http://").map(|s| format!("https://{s}")).unwrap_or_else(|| url.into());
    let bytes = tags::cover_bytes((*fetch(&url, true, stop)?).clone())?;
    let format = if bytes.starts_with(b"\x89PNG") { gpui::ImageFormat::Png } else { gpui::ImageFormat::Jpeg };
    let source = if group {
        format!("Group cover from {}", data["release"].as_str().ok_or("Unknown source edition")?)
    } else {
        format!("Release {id}")
    };
    Ok(Art { id, image: Arc::new(gpui::Image::from_bytes(format, bytes.clone())), bytes: Arc::new(bytes), source })
}

#[derive(Clone, Debug)]
pub enum Query {
    Release(ReleaseId),
    Recording(RecordingId),
    Browse(&'static str, Uuid),
    Search(bool, String),
}
pub fn term(field: &str, value: &str) -> String {
    let mut out = format!("{field}:\"");
    for c in value.chars() {
        if "+-!(){}[]^\"~*?:\\/|&".contains(c) {
            out.push('\\')
        }
        out.push(c)
    }
    out.push('"');
    out
}
impl Query {
    fn url(&self, offset: usize) -> String {
        let mut u = Url::parse("https://musicbrainz.org/ws/2/").unwrap();
        let (path, key, value) = match self {
            Self::Release(id) => {
                (format!("release/{}", id.0), "inc", "recordings artist-credits release-groups labels".into())
            }
            Self::Recording(id) => (format!("recording/{}", id.0), "inc", "artist-credits isrcs".into()),
            Self::Browse(k, id) => ("release".into(), *k, id.to_string()),
            Self::Search(rec, q) => (if *rec { "recording" } else { "release" }.into(), "query", q.clone()),
        };
        u = u.join(&path).unwrap();
        u.query_pairs_mut().append_pair("fmt", "json").append_pair(key, &value);
        if key != "inc" {
            u.query_pairs_mut().append_pair("limit", "25").append_pair("offset", &offset.to_string());
            if key != "query" {
                u.query_pairs_mut().append_pair("inc", "artist-credits labels media");
            }
        }
        u.into()
    }
    pub fn load(&self, offset: usize, stop: &Cancel) -> Result<Value, String> {
        let v = json(&self.url(offset), false, stop)?;
        match self {
            Self::Release(id) if uuid(&v["id"]) != Some(id.0) => Err("Wrong release returned".into()),
            Self::Recording(id) if uuid(&v["id"]) != Some(id.0) => Err("Wrong recording returned".into()),
            _ => Ok(v),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spacing_and_encoding() {
        let now = Instant::now();
        let mut next = None;
        assert_eq!(reserve(&mut next, now), None);
        assert_eq!(reserve(&mut next, now), Some(Duration::from_millis(1100)));
        assert!(Query::Release(ReleaseId(Uuid::from_u128(1))).url(0).contains("recordings+artist-credits"));
        assert_eq!(term("artist", "A+B"), "artist:\"A\\+B\"");
        assert!(!trusted(&Url::parse("https://archive.org.example.org/a").unwrap()));
        assert!(gate(&Arc::new(AtomicBool::new(true))).is_err());
    }
}

use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};
use symphonia::core::{audio::SampleBuffer, codecs::DecoderOptions, errors::Error};

pub fn available() -> bool {
    cfg!(any(target_os = "macos", windows)) && app_key().is_ok()
}
fn app_key() -> Result<String, String> {
    std::env::var("ODEION_ACOUSTID_APP_KEY")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .ok_or("Missing Odeion application key".into())
}
fn entry() -> Result<keyring::Entry, String> {
    if !cfg!(any(target_os = "macos", windows)) {
        return Err("No native credential store".into());
    }
    keyring::Entry::new("Odeion", "AcoustID").map_err(|_| "Can't open credential store".into())
}
pub fn change(key: Option<String>) -> Result<String, String> {
    let e = entry()?;
    match key {
        Some(k) if !k.trim().is_empty() => {
            e.set_password(k.trim()).map(|_| "User key saved".into()).map_err(|_| "Couldn't save user key".into())
        }
        Some(_) => Err("Empty key".into()),
        None => e.delete_credential().map(|_| "Disconnected".into()).map_err(|_| "No key removed".into()),
    }
}
pub(super) fn fingerprint(f: &Local, stop: &api::Cancel) -> Result<String, String> {
    if tags::stamp(&f.path)? != f.stamp {
        return Err("File changed".into());
    }
    let mut format = crate::wave::open(&f.path)?;
    let track = format.default_track().ok_or("No audio track")?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let config = Configuration::preset_test2();
    let mut fp = Fingerprinter::new(&config);
    let mut spec = None;
    let mut left = 0;
    loop {
        api::active(stop)?;
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != id {
            continue;
        }
        let pcm = decoder.decode(&packet).map_err(|e| e.to_string())?;
        let s = *pcm.spec();
        let channels = s.channels.count();
        if spec.is_none() {
            if !(1..=8).contains(&channels) || !(1000..=384000).contains(&s.rate) {
                return Err("Unsupported audio format".into());
            }
            fp.start(s.rate, channels as u32).map_err(|_| "Can't fingerprint this format")?;
            left = s.rate as usize * 120 * channels;
            spec = Some(s);
        }
        if spec != Some(s) || pcm.frames() > 1 << 20 {
            return Err("Invalid audio packet".into());
        }
        let mut buf = SampleBuffer::<i16>::new(pcm.frames() as u64, s);
        buf.copy_interleaved_ref(pcm);
        let n = buf.len().min(left);
        for chunk in buf.samples()[..n].chunks(4096 * channels) {
            fp.consume(chunk)
        }
        left -= n;
        if left == 0 {
            break;
        }
    }
    if spec.is_none() {
        return Err("No samples".into());
    }
    fp.finish();
    if fp.fingerprint().is_empty() {
        return Err("Too short to identify".into());
    }
    Ok(URL_SAFE_NO_PAD.encode(FingerprintCompressor::from(&config).compress(fp.fingerprint())))
}
pub type Hits = Vec<(RecordingId, String)>;
fn hits(v: &Value) -> Result<Hits, String> {
    if v["error"]["code"] == 21 {
        return Err("AcoustID needs a valid user key. Reconnect.".into());
    }
    if v["status"] != "ok" {
        return Err("AcoustID rejected lookup. Check the app and user keys.".into());
    }
    let mut rows = vec![];
    for hit in list(&v["results"]) {
        let Some(cluster) = uuid(&hit["id"]).map(AcoustId) else { continue };
        for r in list(&hit["recordings"]) {
            if let Some(id) = uuid(&r["id"]) {
                rows.push((
                    RecordingId(id),
                    format!("{} · {} · cluster {} · score {}", text(&r["title"]), id, cluster.0, hit["score"]),
                ))
            }
        }
    }
    if rows.is_empty() {
        return Err("No linked recordings".into());
    }
    Ok(rows)
}
pub fn identify(f: &Local, stop: &api::Cancel) -> Result<Hits, String> {
    let secret = |key: String| {
        let mut header = ureq::http::HeaderValue::from_str(&key).map_err(|_| "Invalid AcoustID key")?;
        header.set_sensitive(true);
        Ok::<_, String>(header)
    };
    let app = secret(app_key()?)?;
    let user = entry()?.get_password().map_err(|_| "Connect an AcoustID user key first")?;
    let user = secret(user)?;
    let seconds = (f.ms + 500) / 1000;
    if seconds == 0 {
        return Err("Unknown duration".into());
    }
    let fp = fingerprint(f, stop)?;
    if tags::stamp(&f.path)? != f.stamp {
        return Err("File changed during identification".into());
    }
    api::gate(stop)?;
    let mut response = api::client()
        .post("https://api.acoustid.org/v2/lookup")
        .header("Acoustid-App-Key", &app)
        .header("Acoustid-User-Key", &user)
        .send_form([
            ("format", "json"),
            ("meta", "recordings"),
            ("duration", &seconds.to_string()),
            ("fingerprint", &fp),
        ])
        .map_err(|_| "Can't connect to AcoustID")?;
    let status = response.status();
    let bytes =
        response.body_mut().with_config().limit(2 << 20).read_to_vec().map_err(|_| "Incomplete AcoustID reply")?;
    let v = serde_json::from_slice(&bytes).map_err(|_| format!("Invalid AcoustID reply ({status})"))?;
    let rows = hits(&v)?;
    if !status.is_success() {
        return Err(format!("AcoustID returned {status}"));
    }
    Ok(rows)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clusters_are_not_recordings() {
        let mut v = serde_json::json!({"status":"ok","results":[{"id":Uuid::from_u128(1).to_string()}]});
        assert!(hits(&v).is_err());
        v["results"][0]["recordings"] =
            serde_json::json!([{"id":Uuid::from_u128(2).to_string()},{"id":Uuid::from_u128(3).to_string()}]);
        assert_eq!(hits(&v).unwrap().len(), 2);
        assert!(hits(&serde_json::json!({"error":{"code":21}})).unwrap_err().contains("key"));
    }
}

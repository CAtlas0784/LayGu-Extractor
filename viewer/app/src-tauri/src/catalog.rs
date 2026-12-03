//! Online key tables and release histories (hoyo-files), fetched without being
//! asked. Every download is checked for shape before it replaces a good file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use parking_lot::Mutex;
use usm_core::games::GameId;
use usm_core::history::History;
use usm_core::keys::KeyStore;

use crate::state::AppState;

static LOCK: Mutex<()> = Mutex::new(());

fn download(name: &str) -> Result<String, String> {
    let urls = [
        (format!("https://raw.githubusercontent.com/Furina1027/hoyo-files/main/pkg_version/usm/{name}"), false),
        (format!("https://api.github.com/repos/Furina1027/hoyo-files/contents/pkg_version/usm/{name}"), true),
    ];
    let mut last = String::new();
    for (url, api) in urls {
        let mut req = ureq::get(&url).timeout(Duration::from_secs(60)).set("User-Agent", "laygu-viewer");
        if api {
            req = req.set("Accept", "application/vnd.github.raw");
        }
        match req.call().map_err(|e| e.to_string()).and_then(|r| r.into_string().map_err(|e| e.to_string())) {
            Ok(body) => return Ok(body),
            Err(e) => last = e,
        }
    }
    Err(format!("download failed: {last}"))
}

fn is_hex(v: &serde_json::Value, len: usize) -> bool {
    v.as_str().is_some_and(|s| s.len() == len && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// `{stem: "16hex" | {aes: 32hex} | {mask: 16hex}}`, or `{keys: {path: "16hex"}}`.
fn looks_like_keys(body: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else { return false };
    let Some(obj) = v.get("keys").unwrap_or(&v).as_object() else { return false };
    let good = |e: &serde_json::Value| is_hex(e, 16) || e.get("aes").is_some_and(|a| is_hex(a, 32)) || e.get("mask").is_some_and(|m| is_hex(m, 16));
    let valid = obj.values().filter(|e| good(e)).count();
    valid > 0 && valid * 2 >= obj.len()
}

fn looks_like_history(body: &str) -> bool {
    History::parse(body).is_some_and(|h| h.len() >= 10)
}

fn age(p: &Path) -> Option<Duration> {
    std::fs::metadata(p).ok()?.modified().ok()?.elapsed().ok()
}

/// Download whatever is older than `max_age`; true if any file's content changed.
pub fn sync(st: &AppState, id: GameId, max_age: Duration) -> Result<bool, String> {
    let _guard = LOCK.lock();
    let dir = st.data_dir.join("keys");
    let mut wanted: Vec<(PathBuf, fn(&str) -> bool)> = KeyStore::catalog_files(id).into_iter().map(|n| (dir.join(n), looks_like_keys as fn(&str) -> bool)).collect();
    wanted.extend(st.history_path(id).map(|p| (p, looks_like_history as fn(&str) -> bool)));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (mut changed, mut failed) = (false, None);
    for (dst, valid) in wanted {
        if age(&dst).is_some_and(|a| a <= max_age) {
            continue;
        }
        let name = dst.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let r = download(&name).and_then(|body| {
            if !valid(&body) {
                return Err(format!("{name}: shape not recognised; kept the old one"));
            }
            let differs = std::fs::read_to_string(&dst).ok().as_deref() != Some(body.as_str());
            let tmp = dst.with_extension("json.tmp");
            std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, &dst)).map_err(|e| e.to_string())?;
            Ok(differs)
        });
        match r {
            Ok(d) => changed |= d,
            Err(e) => failed = Some(e),
        }
    }
    if changed {
        st.reload_keys();
    }
    failed.map_or(Ok(changed), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_key_tables() {
        assert!(looks_like_keys(r#"{"A":"000000000B3E3FD5","B":{"aes":"e4d259262c6fbfebe98ae7a95577c79d"},"C":{"mask":"0000000000000000"}}"#));
        assert!(looks_like_keys(r#"{"_note":"x","keys":{"Activity/A":"00052552274807B8"}}"#));
        assert!(!looks_like_keys(r#"{"message":"Not Found"}"#));
        assert!(!looks_like_keys("<html>"));
    }
}

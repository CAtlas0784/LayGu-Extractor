//! `media://` URI scheme: serves thumbnails and preview videos from the app
//! data folder (and nothing else) with HTTP Range support for video seeking.
//! On Windows/WebView2 the page reaches it as `http://media.localhost/<path>`.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use tauri::http::{header, Request, Response, StatusCode};

const MAX_CHUNK: u64 = 4 * 1024 * 1024;

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

fn status(code: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(code).header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*").body(Vec::new()).unwrap()
}

/// Decode `%XX` escapes of the request path.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolve the request to a file strictly inside `root`.
///
/// Containment is checked lexically (no `..`, component-wise prefix match,
/// case-insensitive) instead of comparing canonical paths: under MSIX
/// AppData virtualization a file canonicalizes to
/// `…\Packages\<pkg>\LocalCache\Roaming\…` while the root does not, which
/// made every request look like it escaped the data folder.
fn resolve(root: &Path, req: &Request<Vec<u8>>) -> Option<PathBuf> {
    use std::path::Component;
    let raw = percent_decode(req.uri().path().trim_start_matches('/'));
    let candidate = PathBuf::from(&raw);
    if candidate.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let candidate = if candidate.is_absolute() { candidate } else { root.join(candidate) };
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .filter(|c| !matches!(c, Component::CurDir))
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let (c, r) = (norm(&candidate), norm(root));
    if c.len() > r.len() && c[..r.len()] == r[..] && candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

pub fn handle(root: &Path, req: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let Some(path) = resolve(root, &req) else { return status(StatusCode::NOT_FOUND) };
    let Ok(mut f) = std::fs::File::open(&path) else { return status(StatusCode::NOT_FOUND) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let ty = mime(&path);

    let range = req
        .headers()
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.split(',').next())
        .map(|v| v.trim().to_string());

    if let Some(r) = range {
        let (s, e) = r.split_once('-').unwrap_or((&r, ""));
        let (start, end) = match (s.parse::<u64>().ok(), e.parse::<u64>().ok()) {
            (Some(s), Some(e)) => (s, e.min(len.saturating_sub(1))),
            (Some(s), None) => (s, (s + MAX_CHUNK - 1).min(len.saturating_sub(1))),
            (None, Some(n)) => (len.saturating_sub(n), len.saturating_sub(1)),
            (None, None) => (0, len.saturating_sub(1)),
        };
        if len == 0 || start >= len || start > end {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Vec::new())
                .unwrap();
        }
        let n = end - start + 1;
        let mut buf = vec![0u8; n as usize];
        if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
            return status(StatusCode::INTERNAL_SERVER_ERROR);
        }
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, ty)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
            .header(header::CONTENT_LENGTH, n.to_string())
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(buf)
            .unwrap();
    }

    let mut buf = Vec::with_capacity(len as usize);
    if f.read_to_end(&mut buf).is_err() {
        return status(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, ty)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::CACHE_CONTROL, if ty.starts_with("image/") { "max-age=31536000, immutable" } else { "no-cache" })
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(buf)
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode() {
        assert_eq!(percent_decode("C%3A%5Cx%20y.jpg"), "C:\\x y.jpg");
    }

    #[test]
    fn serves_only_inside_root_with_ranges() {
        let root = tempfile_dir();
        let inside = root.join("thumbs").join("a.jpg");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        std::fs::write(&inside, b"0123456789").unwrap();
        let outside = root.parent().unwrap().join("laygu-outside.txt");
        std::fs::write(&outside, b"secret").unwrap();

        let req = |p: &str, range: Option<&str>| {
            let mut b = Request::builder().uri(format!("http://media.localhost/{p}"));
            if let Some(r) = range {
                b = b.header(header::RANGE, r);
            }
            b.body(Vec::new()).unwrap()
        };
        let r = handle(&root, req("thumbs/a.jpg", None));
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.body(), b"0123456789");
        let r = handle(&root, req("thumbs/a.jpg", Some("bytes=2-4")));
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r.body(), b"234");
        let r = handle(&root, req("thumbs/a.jpg", Some("bytes=-3")));
        assert_eq!(r.body(), b"789");
        let enc = outside.to_string_lossy().replace(':', "%3A").replace('\\', "%5C");
        assert_eq!(handle(&root, req(&enc, None)).status(), StatusCode::NOT_FOUND);
        assert_eq!(handle(&root, req("../laygu-outside.txt", None)).status(), StatusCode::NOT_FOUND);
        let _ = std::fs::remove_file(outside);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn absolute_encoded_windows_path_inside_root() {
        let root = std::env::temp_dir().join(format!("laygu-media-abs-{}", std::process::id()));
        let f = root.join("thumbs").join("hsr").join("x.jpg");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, b"jpg").unwrap();
        let enc: String = f
            .to_string_lossy()
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        let req = Request::builder().uri(format!("http://media.localhost/{enc}?v=123")).body(Vec::new()).unwrap();
        eprintln!("uri path = {}", req.uri().path());
        let r = handle(&root, req);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(r.status(), StatusCode::OK);
    }

    fn tempfile_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!("laygu-media-test-{}", std::process::id())).join("data");
        std::fs::create_dir_all(&p).unwrap();
        p
    }
}

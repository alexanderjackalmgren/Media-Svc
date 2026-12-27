//! Rewrite HLS playlist URIs so the browser stays on this proxy.

use reqwest::Url;

/// Resolves every media URI against `base` and replaces it with `map(url)`.
pub fn rewrite_playlist(text: &str, base: &Url, mut map: impl FnMut(&Url) -> String) -> Result<String, String> {
    let mut out = String::with_capacity(text.len() + 64);
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        let line_no = i + 1;
        let (line, nl) = match raw.strip_suffix('\n') {
            Some(line) => (line.strip_suffix('\r').unwrap_or(line), "\n"),
            None => (raw, ""),
        };
        let rewritten = if line.starts_with('#') {
            rewrite_tag(line, base, &mut map).map_err(|e| format!("playlist line {line_no}: {e}"))?
        } else if line.trim().is_empty() {
            line.to_owned()
        } else {
            let target = resolve(base, line.trim()).map_err(|e| format!("playlist line {line_no}: {e}"))?;
            map(&target)
        };
        out.push_str(&rewritten);
        out.push_str(nl);
    }
    Ok(out)
}

pub fn looks_like_playlist(url: &Url, content_type: Option<&str>, prefix: &[u8]) -> bool {
    let path = url.path().to_ascii_lowercase();
    if path.ends_with(".m3u8") || path.ends_with(".m3u") {
        return true;
    }
    if content_type.is_some_and(|ct| {
        let ct = ct.to_ascii_lowercase();
        ct.contains("mpegurl") || ct.contains("application/vnd.apple.mpegurl") || ct.contains("audio/x-mpegurl")
    }) {
        return true;
    }
    let start = prefix.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(prefix.len());
    prefix[start..].starts_with(b"#EXTM3U")
}

fn rewrite_tag(line: &str, base: &Url, map: &mut impl FnMut(&Url) -> String) -> Result<String, String> {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = find_uri_attr(rest) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (consumed, uri) = parse_uri_attr(rest)?;
        let replacement = match uri {
            Some(uri) if !uri.starts_with("data:") => {
                let target = resolve(base, uri)?;
                format!("URI=\"{}\"", map(&target))
            }
            Some(uri) => format!("URI=\"{uri}\""),
            None => rest[..consumed].to_owned(),
        };
        out.push_str(&replacement);
        rest = &rest[consumed..];
    }
    out.push_str(rest);
    Ok(out)
}

fn find_uri_attr(s: &str) -> Option<usize> {
    let upper = s.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let mut from = 0;
    while let Some(rel) = upper[from..].find("URI=") {
        let i = from + rel;
        let boundary = i == 0 || matches!(bytes[i - 1], b':' | b',' | b' ' | b'\t');
        if boundary {
            return Some(i);
        }
        from = i + 4;
    }
    None
}

fn parse_uri_attr(s: &str) -> Result<(usize, Option<&str>), String> {
    let rest = s.get(4..).ok_or("truncated URI attribute")?;
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"').ok_or("unterminated URI attribute")?;
        Ok((4 + 1 + end + 1, Some(&quoted[..end])))
    } else if let Some(quoted) = rest.strip_prefix('\'') {
        let end = quoted.find('\'').ok_or("unterminated URI attribute")?;
        Ok((4 + 1 + end + 1, Some(&quoted[..end])))
    } else {
        let end = rest.find([',', ' ', '\t']).unwrap_or(rest.len());
        Ok((4 + end, Some(&rest[..end])))
    }
}

fn resolve(base: &Url, uri: &str) -> Result<Url, String> {
    let url = base.join(uri).map_err(|_| format!("'{uri}' is not a valid URI"))?;
    if matches!(url.scheme(), "http" | "https") {
        Ok(url)
    } else {
        Err(format!("'{uri}' is not an http(s) URI"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cdn.example/show/index.m3u8").unwrap()
    }

    fn map(url: &Url) -> String {
        format!("/api/stream/segment?u={}", url.as_str())
    }

    #[test]
    fn rewrites_relative_absolute_and_tag_uris() {
        let playlist = "\
#EXTM3U
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"
#EXT-X-MAP:URI=\"init.mp4\"
#EXT-X-MEDIA:TYPE=AUDIO,URI=\"audio.m3u8\"
#EXTINF:6.0,
seg0.ts
#EXTINF:6.0,
https://other.example/seg1.ts
";
        let out = rewrite_playlist(playlist, &base(), map).unwrap();
        assert!(out.contains("URI=\"/api/stream/segment?u=https://cdn.example/show/key.bin\""));
        assert!(out.contains("URI=\"/api/stream/segment?u=https://cdn.example/show/init.mp4\""));
        assert!(out.contains("URI=\"/api/stream/segment?u=https://cdn.example/show/audio.m3u8\""));
        assert!(out.contains("/api/stream/segment?u=https://cdn.example/show/seg0.ts"));
        assert!(out.contains("/api/stream/segment?u=https://other.example/seg1.ts"));
        assert!(out.contains("#EXTINF:6.0,"));
    }

    #[test]
    fn detects_playlists() {
        let url = Url::parse("https://cdn.example/a").unwrap();
        assert!(looks_like_playlist(&url, Some("application/vnd.apple.mpegurl"), b""));
        assert!(looks_like_playlist(&url, None, b"\n#EXTM3U\n"));
        assert!(!looks_like_playlist(&url, Some("video/mp4"), b"\x00\x00ftyp"));
        let named = Url::parse("https://cdn.example/a.m3u8").unwrap();
        assert!(looks_like_playlist(&named, None, b""));
    }

    #[test]
    fn rejects_non_http_uris() {
        let err = rewrite_playlist("#EXTM3U\nfile:///etc/passwd\n", &base(), map).unwrap_err();
        assert!(err.contains("http(s)"));
    }
}

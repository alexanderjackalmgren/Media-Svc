//! Resolve an embed player page to an HLS URL the existing proxy can relay.
//!
//! Hosts come from the configured embed URL. Encryption keys are read from the
//! player scripts that page already loads, so provider secrets stay out of this
//! repository. Player markup, script order, and source paths are discovered from
//! the page so a renamed player element or an extra script does not break tunnel
//! playback.

use aes::Aes256;
use base64::Engine;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use reqwest::{header, Client, Url};
use serde::Serialize;
use serde_json::Value;

use crate::{config::Config, resolver::Lang};

use super::{rule_for, ProxyError};

const MAX_HTML_BYTES: usize = 512 * 1024;
const MAX_SCRIPT_BYTES: usize = 512 * 1024;
const MAX_JSON_BYTES: usize = 256 * 1024;
const MAX_SCRIPTS: usize = 24;
const EMBED_UA: &str = "Mozilla/5.0";
const DEFAULT_SOURCE_PATHS: &[&str] = &["stream/getSourcesNew", "stream/getSources"];
const ID_ATTRS: &[&str] = &["data-id", "data-realid", "data-episode-id", "data-episode", "data-media-id"];
const KEY_MARKERS: &[&str] = &["SOURCE_ENC_KEY", "sourceEncKey", "source_enc_key"];
const IV_MARKERS: &[&str] = &["SOURCE_ENC_IV", "sourceEncIv", "source_enc_iv"];

type Aes256CbcDec = cbc::Decryptor<Aes256>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionTrack {
    pub label: String,
    pub lang: String,
    pub default: bool,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SkipRange {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmbedPlayback {
    pub url: String,
    pub tracks: Vec<CaptionTrack>,
    pub intro: Option<SkipRange>,
    pub outro: Option<SkipRange>,
}

pub async fn resolve_embed(
    http: &Client,
    config: &Config,
    provider: &str,
    embed_url: &str,
    lang: Lang,
) -> Result<String, ProxyError> {
    Ok(resolve_embed_playback(http, config, provider, embed_url, lang).await?.url)
}

pub async fn resolve_embed_playback(
    http: &Client,
    config: &Config,
    provider: &str,
    embed_url: &str,
    lang: Lang,
) -> Result<EmbedPlayback, ProxyError> {
    let mut page = Url::parse(embed_url)
        .map_err(|_| ProxyError::NotPlayable("The embed source is not a valid URL.".into()))?;
    if !matches!(page.scheme(), "http" | "https") {
        return Err(ProxyError::NotPlayable("The embed source must be an http(s) URL.".into()));
    }
    let mut origin = page.origin().ascii_serialization();
    let mut html = fetch_text(http, config, provider, &page, &origin, false, MAX_HTML_BYTES).await?;
    if first_playlist_url(&html, &page).is_none() && player_id(&html).is_none() {
        if let Some(next) = iframe_page(&page, &html) {
            origin = next.origin().ascii_serialization();
            html = fetch_text(http, config, provider, &next, &origin, false, MAX_HTML_BYTES).await?;
            page = next;
        }
    }
    if let Some(direct) = first_playlist_url(&html, &page) {
        return Ok(EmbedPlayback {
            url: finish_url(config, provider, with_audio_type(direct, lang))?,
            tracks: Vec::new(),
            intro: None,
            outro: None,
        });
    }
    let episode_id = player_id(&html).ok_or_else(|| {
        ProxyError::NotPlayable("Media-Svc could not find a playable stream in this embed player.".into())
    })?;
    let scripts = load_scripts(http, config, provider, &page, &origin, &html).await;
    let paths = source_paths(&html, &scripts);
    let payload = fetch_sources(http, config, provider, &page, &origin, &episode_id, &paths).await?;
    let sources = sources_value(&html, &scripts, &payload)?;
    let file = source_file(&sources).ok_or_else(|| {
        ProxyError::NotPlayable("The embed player did not return a stream URL.".into())
    })?;
    let resolved = page.join(&file).map_err(|_| {
        ProxyError::NotPlayable("The embed player returned an invalid stream URL.".into())
    })?;
    if !matches!(resolved.scheme(), "http" | "https") {
        return Err(ProxyError::NotPlayable("The embed stream must be an http(s) URL.".into()));
    }
    Ok(EmbedPlayback {
        url: finish_url(config, provider, with_audio_type(resolved.to_string(), lang))?,
        tracks: caption_tracks(config, provider, &page, &payload, &sources),
        intro: skip_range(payload.get("intro")).or_else(|| skip_range(sources.get("intro"))),
        outro: skip_range(payload.get("outro")).or_else(|| skip_range(sources.get("outro"))),
    })
}

fn skip_range(value: Option<&Value>) -> Option<SkipRange> {
    let value = value?;
    let (start, end) = if let Some(object) = value.as_object() {
        (json_secs(object.get("start")?)?, json_secs(object.get("end")?)?)
    } else if let Some(items) = value.as_array() {
        (json_secs(items.first()?)?, json_secs(items.get(1)?)?)
    } else {
        return None;
    };
    (start.is_finite() && end.is_finite() && start >= 0.0 && end > start).then_some(SkipRange { start, end })
}

fn json_secs(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_u64().map(|n| n as f64))
        .or_else(|| value.as_str()?.parse().ok())
}

fn finish_url(config: &Config, provider: &str, url: String) -> Result<String, ProxyError> {
    let parsed = Url::parse(&url)
        .map_err(|_| ProxyError::NotPlayable("The embed player returned an invalid stream URL.".into()))?;
    if let Some(rule) = rule_for(config, provider)? {
        if let Some(host) = parsed.host_str() {
            if !rule.allows_host(host) {
                return Err(ProxyError::NotPlayable(format!(
                    "'{host}' is not in allowed_hosts for provider '{provider}'."
                )));
            }
        }
    }
    Ok(url)
}

async fn fetch_sources(
    http: &Client,
    config: &Config,
    provider: &str,
    page: &Url,
    origin: &str,
    episode_id: &str,
    paths: &[String],
) -> Result<Value, ProxyError> {
    let mut last = ProxyError::NotPlayable("Could not load stream sources from the embed player.".into());
    for path in paths {
        let mut url = page.clone();
        url.set_path(&format!("/{path}"));
        url.set_query(None);
        url.query_pairs_mut()
            .append_pair("id", episode_id)
            .append_pair("platform", "OTHER")
            .append_pair("st", "other");
        match fetch_text(http, config, provider, &url, origin, true, MAX_JSON_BYTES).await {
            Ok(body) => match serde_json::from_str::<Value>(&body) {
                Ok(value) if value.get("error").is_none() => return Ok(value),
                Ok(_) => last = ProxyError::Rejected("The embed player refused the source lookup.".into()),
                Err(_) => last = ProxyError::Rejected("The embed player returned an unreadable source list.".into()),
            },
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn sources_value(html: &str, scripts: &[String], payload: &Value) -> Result<Value, ProxyError> {
    if let Some(sources) = payload.get("sources") {
        return Ok(sources.clone());
    }
    let Some(enc) = payload.get("enc").and_then(Value::as_str) else {
        return Err(ProxyError::NotPlayable("The embed player did not return stream sources.".into()));
    };
    let (key, iv) = encryption_keys(html, scripts)?;
    let plain = decrypt_sources(enc, &key, &iv)?;
    serde_json::from_slice(&plain)
        .map_err(|_| ProxyError::Rejected("The embed player returned sources Media-Svc could not read.".into()))
}

fn encryption_keys(html: &str, scripts: &[String]) -> Result<(String, String), ProxyError> {
    if let Some(keys) = keys_in(html) {
        return Ok(keys);
    }
    for script in scripts {
        if let Some(keys) = keys_in(script) {
            return Ok(keys);
        }
    }
    Err(ProxyError::NotPlayable(
        "Media-Svc could not read the embed player's source keys.".into(),
    ))
}

async fn load_scripts(
    http: &Client,
    config: &Config,
    provider: &str,
    page: &Url,
    origin: &str,
    html: &str,
) -> Vec<String> {
    let mut texts = inline_scripts(html);
    let mut fetched = 0;
    for src in ranked_script_srcs(html) {
        let Ok(url) = page.join(&src) else { continue };
        if url.origin().ascii_serialization() != origin {
            continue;
        }
        if fetched >= MAX_SCRIPTS {
            break;
        }
        fetched += 1;
        if let Ok(script) = fetch_text(http, config, provider, &url, origin, false, MAX_SCRIPT_BYTES).await {
            texts.push(script);
        }
    }
    texts
}

async fn fetch_text(
    http: &Client,
    config: &Config,
    provider: &str,
    url: &Url,
    origin: &str,
    ajax: bool,
    limit: usize,
) -> Result<String, ProxyError> {
    let mut request = http
        .get(url.clone())
        .header(header::USER_AGENT, EMBED_UA)
        .header(header::ACCEPT_ENCODING, "identity")
        .header(header::REFERER, page_referer(origin))
        .header(header::ORIGIN, origin);
    if ajax {
        request = request
            .header("X-Requested-With", "XMLHttpRequest")
            .header(header::ACCEPT, "application/json, text/javascript, */*; q=0.01");
    }
    if let Some(rule) = rule_for(config, provider)? {
        if let Some(ua) = &rule.user_agent {
            request = request.header(header::USER_AGENT, ua);
        }
        if let Some(referer) = &rule.referer {
            request = request.header(header::REFERER, referer);
        }
        if let Some(rule_origin) = &rule.origin {
            request = request.header(header::ORIGIN, rule_origin);
        }
    }
    let response = request.send().await.map_err(classify_reqwest)?;
    if !response.status().is_success() {
        return Err(ProxyError::Rejected(format!(
            "The embed player returned {}.",
            response.status()
        )));
    }
    let bytes = response.bytes().await.map_err(classify_reqwest)?;
    if bytes.len() > limit {
        return Err(ProxyError::Rejected("The embed player response was too large.".into()));
    }
    String::from_utf8(bytes.to_vec())
        .map_err(|_| ProxyError::Rejected("The embed player returned non-text data.".into()))
}

fn classify_reqwest(error: reqwest::Error) -> ProxyError {
    if error.is_timeout() {
        ProxyError::Timeout
    } else {
        ProxyError::Unavailable(error.to_string())
    }
}

fn page_referer(origin: &str) -> String {
    if origin.ends_with('/') {
        origin.to_owned()
    } else {
        format!("{origin}/")
    }
}

fn player_id(html: &str) -> Option<String> {
    if let Some(id) = player_scope_id(html) {
        return Some(id);
    }
    for name in ID_ATTRS {
        if let Some(id) = attr_value(html, name).filter(|id| valid_player_id(id)) {
            return Some(id);
        }
    }
    json_id(html)
}

fn player_scope_id(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("player") {
        let at = from + rel;
        let start = html[..at].rfind('<').unwrap_or(at);
        let end = html[at..].find('>').map(|n| at + n).unwrap_or(html.len());
        let tag = &html[start..end];
        for name in ID_ATTRS {
            if let Some(id) = attr_value(tag, name).filter(|id| valid_player_id(id)) {
                return Some(id);
            }
        }
        from = at + 6;
    }
    None
}

fn valid_player_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn json_id(html: &str) -> Option<String> {
    for marker in ["\"episodeId\"", "\"episode_id\"", "\"embed_id\"", "\"id\""] {
        let Some(at) = html.find(marker) else { continue };
        let rest = html[at + marker.len()..].trim_start();
        let rest = rest.strip_prefix(':')?.trim_start();
        let quote = rest.chars().next()?;
        let raw = if quote == '"' || quote == '\'' {
            let body = &rest[quote.len_utf8()..];
            let end = body.find(quote)?;
            &body[..end]
        } else {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_').unwrap_or(rest.len());
            &rest[..end]
        };
        if valid_player_id(raw) {
            return Some(raw.to_owned());
        }
    }
    None
}

fn attr_value(html: &str, name: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(&needle) {
        let at = from + rel;
        let before_ok = at == 0 || !is_attr_char(html.as_bytes()[at - 1]);
        let after = at + needle.len();
        if before_ok && after <= html.len() {
            let rest = html[after..].trim_start();
            if let Some(value) = rest.strip_prefix('=') {
                let value = value.trim_start();
                if let Some(parsed) = parse_attr_token(value) {
                    return Some(parsed);
                }
            }
        }
        from = at + needle.len();
    }
    None
}

fn is_attr_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn parse_attr_token(value: &str) -> Option<String> {
    let quote = value.chars().next()?;
    if quote == '"' || quote == '\'' {
        let body = &value[quote.len_utf8()..];
        let end = body.find(quote)?;
        Some(body[..end].to_owned())
    } else {
        let end = value
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(value.len());
        let token = &value[..end];
        (!token.is_empty()).then(|| token.to_owned())
    }
}

fn ranked_script_srcs(html: &str) -> Vec<String> {
    let mut ranked = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.to_ascii_lowercase().find("<script") {
        rest = &rest[at + 7..];
        let Some(tag_end) = rest.find('>') else { break };
        let tag = &rest[..tag_end];
        if let Some(src) = attr_value(tag, "src") {
            let score = script_score(&src);
            ranked.push((score, src));
        }
        rest = &rest[tag_end + 1..];
    }
    ranked.sort_by_key(|a| std::cmp::Reverse(a.0));
    ranked.into_iter().map(|(_, src)| src).collect()
}

fn script_score(src: &str) -> u8 {
    let lower = src.to_ascii_lowercase();
    if lower.contains("player") || lower.contains("source") || lower.contains("client") {
        2
    } else if lower.contains("embed") || lower.contains("watch") {
        1
    } else {
        0
    }
}

fn inline_scripts(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("<script") {
        let at = from + rel;
        let Some(tag_end) = html[at..].find('>') else { break };
        let tag = &html[at..at + tag_end];
        let body_start = at + tag_end + 1;
        let Some(close) = lower[body_start..].find("</script>") else { break };
        if attr_value(tag, "src").is_none() {
            out.push(html[body_start..body_start + close].to_owned());
        }
        from = body_start + close + 9;
    }
    out
}

fn iframe_page(page: &Url, html: &str) -> Option<Url> {
    let lower = html.to_ascii_lowercase();
    let at = lower.find("<iframe")?;
    let tag_end = html[at..].find('>')? + at;
    let src = attr_value(&html[at..tag_end], "src")?;
    let next = page.join(&src).ok()?;
    (matches!(next.scheme(), "http" | "https") && next.origin() == page.origin()).then_some(next)
}

fn source_paths(html: &str, scripts: &[String]) -> Vec<String> {
    let mut paths = Vec::new();
    collect_source_paths(html, &mut paths);
    for script in scripts {
        collect_source_paths(script, &mut paths);
    }
    for fallback in DEFAULT_SOURCE_PATHS {
        if !paths.iter().any(|path| path == fallback) {
            paths.push((*fallback).to_owned());
        }
    }
    paths.sort_by_key(|path| !path.contains('/'));
    paths
}

fn collect_source_paths(text: &str, paths: &mut Vec<String>) {
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("getsources") {
        let at = from + rel;
        let start = text[..at]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '/' || c == '_' || c == '-'))
            .map(|n| n + 1)
            .unwrap_or(0);
        let end = text[at..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '/' || c == '_' || c == '-'))
            .map(|n| at + n)
            .unwrap_or(text.len());
        let raw = text[start..end].trim_start_matches('/');
        if raw.to_ascii_lowercase().contains("getsources") && !paths.iter().any(|path| path == raw) {
            paths.push(raw.to_owned());
        }
        from = at + 10;
    }
}

fn keys_in(text: &str) -> Option<(String, String)> {
    Some((quoted_marker(text, KEY_MARKERS)?, quoted_marker(text, IV_MARKERS)?))
}

fn quoted_marker(text: &str, markers: &[&str]) -> Option<String> {
    for marker in markers {
        if let Some(value) = quoted_after(text, marker) {
            return Some(value);
        }
    }
    None
}

fn quoted_after(text: &str, marker: &str) -> Option<String> {
    let start = text.find(marker)? + marker.len();
    let rest = text[start..].trim_start();
    let rest = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':')).unwrap_or(rest).trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let body = &rest[quote.len_utf8()..];
    let end = body.find(quote)?;
    Some(body[..end].to_owned())
}

fn decrypt_sources(enc: &str, key: &str, iv: &str) -> Result<Vec<u8>, ProxyError> {
    let mut padded_key = [0u8; 32];
    let key_bytes = key.as_bytes();
    padded_key[..key_bytes.len().min(32)].copy_from_slice(&key_bytes[..key_bytes.len().min(32)]);
    let mut padded_iv = [0u8; 16];
    let iv_bytes = iv.as_bytes();
    padded_iv[..iv_bytes.len().min(16)].copy_from_slice(&iv_bytes[..iv_bytes.len().min(16)]);
    let cipher = decode_b64(enc)
        .map_err(|_| ProxyError::Rejected("The embed player returned an invalid encrypted source list.".into()))?;
    Aes256CbcDec::new(&padded_key.into(), &padded_iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(&cipher)
        .map_err(|_| ProxyError::Rejected("Media-Svc could not decrypt the embed player sources.".into()))
}

fn decode_b64(value: &str) -> Result<Vec<u8>, ()> {
    let mut normalized = value.replace('-', "+").replace('_', "/");
    while !normalized.len().is_multiple_of(4) {
        normalized.push('=');
    }
    base64::engine::general_purpose::STANDARD.decode(normalized).map_err(|_| ())
}

fn caption_tracks(
    config: &Config,
    provider: &str,
    page: &Url,
    payload: &Value,
    sources: &Value,
) -> Vec<CaptionTrack> {
    let mut tracks = Vec::new();
    collect_caption_tracks(config, provider, page, payload.get("tracks"), &mut tracks);
    collect_caption_tracks(config, provider, page, sources.get("tracks"), &mut tracks);
    tracks
}

fn collect_caption_tracks(
    config: &Config,
    provider: &str,
    page: &Url,
    tracks: Option<&Value>,
    out: &mut Vec<CaptionTrack>,
) {
    let Some(Value::Array(items)) = tracks else { return };
    for item in items {
        let Some(kind) = item.get("kind").and_then(Value::as_str) else { continue };
        let kind = kind.to_ascii_lowercase();
        if kind != "captions" && kind != "subtitles" {
            continue;
        }
        let Some(file) = item
            .get("file")
            .or_else(|| item.get("url"))
            .and_then(Value::as_str)
            .filter(|file| !file.is_empty())
        else {
            continue;
        };
        let Ok(resolved) = page.join(file) else { continue };
        if !matches!(resolved.scheme(), "http" | "https") {
            continue;
        }
        let Ok(url) = finish_url(config, provider, resolved.to_string()) else { continue };
        if out.iter().any(|track| track.url == url) {
            continue;
        }
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or("Subtitles")
            .to_owned();
        out.push(CaptionTrack {
            lang: caption_lang(&label),
            label,
            default: item.get("default").and_then(Value::as_bool).unwrap_or(false),
            url,
        });
    }
}

fn caption_lang(label: &str) -> String {
    let lower = label.to_ascii_lowercase();
    let code = if lower.starts_with("english") {
        "en"
    } else if lower.starts_with("arabic") {
        "ar"
    } else if lower.starts_with("french") {
        "fr"
    } else if lower.starts_with("german") {
        "de"
    } else if lower.starts_with("italian") {
        "it"
    } else if lower.starts_with("portuguese") {
        "pt"
    } else if lower.starts_with("russian") {
        "ru"
    } else if lower.starts_with("spanish") {
        "es"
    } else if lower.starts_with("japanese") {
        "ja"
    } else {
        "und"
    };
    code.to_owned()
}

fn source_file(sources: &Value) -> Option<String> {
    let mut found = Vec::new();
    collect_source_files(sources, &mut found);
    found
        .iter()
        .find(|file| file.to_ascii_lowercase().contains(".m3u8"))
        .cloned()
        .or_else(|| found.into_iter().next())
}

fn collect_source_files(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(file) if looks_like_media(file) => found.push(file.clone()),
        Value::Array(items) => {
            for item in items {
                collect_source_files(item, found);
            }
        }
        Value::Object(map) => {
            for key in ["file", "url", "src", "source"] {
                if let Some(file) = map.get(key).and_then(Value::as_str).filter(|file| looks_like_media(file)) {
                    found.push(file.to_owned());
                }
            }
            for nested in map.values() {
                if nested.is_array() || nested.is_object() {
                    collect_source_files(nested, found);
                }
            }
        }
        _ => {}
    }
}

fn looks_like_media(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.contains(".m3u8") || lower.contains(".mp4") || lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with('/')
}

fn first_playlist_url(html: &str, page: &Url) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    let mut fallback = None;
    while let Some(rel) = lower[from..].find(".m3u8") {
        let at = from + rel;
        let start = html[..at].rfind(|c: char| c == '"' || c == '\'' || c.is_whitespace())?;
        let end = html[at..]
            .find(|c: char| c == '"' || c == '\'' || c.is_whitespace())
            .unwrap_or(html.len() - at);
        let raw = html[start + 1..at + end].trim();
        if let Ok(url) = page.join(raw) {
            if matches!(url.scheme(), "http" | "https") {
                let text = url.to_string();
                if text.to_ascii_lowercase().contains("master.m3u8") {
                    return Some(text);
                }
                if fallback.is_none() {
                    fallback = Some(text);
                }
            }
        }
        from = at + 5;
    }
    fallback
}

fn with_audio_type(url: String, lang: Lang) -> String {
    let Ok(parsed) = Url::parse(&url) else { return url };
    let path = parsed.path().to_ascii_lowercase();
    if !path.ends_with("/master.m3u8") && !path.ends_with("master.m3u8") {
        return url;
    }
    if parsed.query_pairs().any(|(key, _)| key == "t") {
        return url;
    }
    let mut next = parsed;
    next.query_pairs_mut().append_pair("t", lang.as_str());
    next.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use axum::{routing::get, Router};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use cbc::cipher::{BlockEncryptMut, KeyIvInit};

    type Aes256CbcEnc = cbc::Encryptor<Aes256>;

    #[test]
    fn reads_player_id_and_keys() {
        let html = r#"<div id="megaplay-player" data-id="104103" data-realid="12352"></div>
            <script src="/lib/e1-player.min.js"></script>"#;
        assert_eq!(player_id(html).as_deref(), Some("104103"));
        assert_eq!(ranked_script_srcs(html), vec!["/lib/e1-player.min.js"]);
        let script = r#"const SOURCE_ENC_KEY="i?LMTAx0Q6,:}50U",SOURCE_ENC_IV="W0;27ToaUpl_P%'c";"#;
        assert_eq!(
            keys_in(script),
            Some(("i?LMTAx0Q6,:}50U".into(), "W0;27ToaUpl_P%'c".into()))
        );
    }

    #[test]
    fn reads_renamed_player_markup() {
        let html = r#"<div id="watch-player" data-id='77881'></div>
            <script src='/lib/embed-client.js'></script>
            <iframe src="/player/inner"></iframe>"#;
        assert_eq!(player_id(html).as_deref(), Some("77881"));
        assert_eq!(ranked_script_srcs(html), vec!["/lib/embed-client.js"]);
        let page = Url::parse("https://provider.example/stream/mal/1/1/sub").unwrap();
        assert_eq!(
            iframe_page(&page, html).unwrap().as_str(),
            "https://provider.example/player/inner"
        );
        let script = "const sourceEncKey = 'short-key'; const sourceEncIv = 'short-iv-value!';";
        assert_eq!(
            keys_in(script),
            Some(("short-key".into(), "short-iv-value!".into()))
        );
        let mut paths = Vec::new();
        collect_source_paths("fetch('/stream/getSourcesAlt?id=1')", &mut paths);
        assert_eq!(paths, vec!["stream/getSourcesAlt"]);
    }

    #[test]
    fn keeps_caption_tracks_and_skips_thumbnails() {
        let config = Config::parse("[providers.primary]\nbase_url = 'https://provider.example'", |_| None).unwrap();
        let page = Url::parse("https://provider.example/stream/mal/1/1/sub").unwrap();
        let payload = serde_json::json!({
            "tracks": [
                {"file": "https://subs.example/en.vtt", "kind": "captions", "label": "English", "default": true},
                {"file": "https://subs.example/thumbs.vtt", "kind": "thumbnails"},
                {"file": "/subs/fr.vtt", "kind": "subtitles", "label": "French"}
            ]
        });
        let tracks = caption_tracks(&config, "primary", &page, &payload, &serde_json::json!({}));
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].label, "English");
        assert_eq!(tracks[0].lang, "en");
        assert!(tracks[0].default);
        assert_eq!(tracks[1].url, "https://provider.example/subs/fr.vtt");
        assert_eq!(tracks[1].lang, "fr");
    }

    #[test]
    fn reads_intro_and_outro_ranges() {
        let object = serde_json::json!({"start": 0, "end": 90});
        assert_eq!(skip_range(Some(&object)), Some(SkipRange { start: 0.0, end: 90.0 }));
        let pair = serde_json::json!([1280, 1369]);
        assert_eq!(skip_range(Some(&pair)), Some(SkipRange { start: 1280.0, end: 1369.0 }));
        let empty = serde_json::json!({"start": 10, "end": 10});
        assert_eq!(skip_range(Some(&empty)), None);
        assert_eq!(skip_range(None), None);
    }

    #[test]
    fn prefers_hls_file_from_nested_sources() {
        let sources = serde_json::json!({
            "sources": [
                {"file": "https://cdn.example/video.mp4"},
                {"url": "https://cdn.example/a/master.m3u8"}
            ]
        });
        assert_eq!(
            source_file(&sources).as_deref(),
            Some("https://cdn.example/a/master.m3u8")
        );
    }

    #[test]
    fn decrypts_padded_aes_sources() {
        let key = "short-key";
        let iv = "short-iv-value!";
        let mut padded_key = [0u8; 32];
        padded_key[..key.len()].copy_from_slice(key.as_bytes());
        let mut padded_iv = [0u8; 16];
        padded_iv[..iv.len()].copy_from_slice(iv.as_bytes());
        let plain = br#"{"file":"https://cdn.example/master.m3u8"}"#;
        let cipher = Aes256CbcEnc::new(&padded_key.into(), &padded_iv.into()).encrypt_padded_vec_mut::<Pkcs7>(plain);
        let enc = URL_SAFE_NO_PAD.encode(cipher);
        let out = decrypt_sources(&enc, key, iv).unwrap();
        assert_eq!(out, plain);
        let sources: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(source_file(&sources).as_deref(), Some("https://cdn.example/master.m3u8"));
    }

    #[test]
    fn appends_audio_type_to_master_playlists() {
        assert_eq!(
            with_audio_type("https://cdn.example/a/master.m3u8".into(), Lang::Dub),
            "https://cdn.example/a/master.m3u8?t=dub"
        );
        assert_eq!(
            with_audio_type("https://cdn.example/a/index.m3u8".into(), Lang::Sub),
            "https://cdn.example/a/index.m3u8"
        );
    }

    #[tokio::test]
    async fn resolves_renamed_player_page_from_local_fixture() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new()
            .route(
                "/embed",
                get(|| async {
                    r#"<html><body>
                        <div id="watch-player" data-id='55'></div>
                        <script src="/lib/embed-client.js"></script>
                    </body></html>"#
                }),
            )
            .route(
                "/lib/embed-client.js",
                get(|| async { "const sourceEncKey='unused'; fetch('/stream/getSourcesAlt?id=55')" }),
            )
            .route(
                "/stream/getSourcesAlt",
                get(|| async { r#"{"sources":{"file":"/cdn/master.m3u8"}}"# }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let config = Config::parse(
            &format!(
                "[providers.primary]\nbase_url = 'http://{addr}'\nallowed_hosts = ['127.0.0.1']"
            ),
            |_| None,
        )
        .unwrap();
        let http = Client::builder().build().unwrap();
        let url = resolve_embed(
            &http,
            &config,
            "primary",
            &format!("http://{addr}/embed"),
            Lang::Sub,
        )
        .await
        .unwrap();
        assert_eq!(url, format!("http://{addr}/cdn/master.m3u8?t=sub"));
    }
}

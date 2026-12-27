//! Resolve an embed player page to an HLS URL the existing proxy can relay.
//!
//! Hosts come from the configured embed URL. Encryption keys are read from the
//! player scripts that page already loads, so provider secrets stay out of this
//! repository.

use aes::Aes256;
use base64::Engine;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use reqwest::{header, Client, Url};
use serde_json::Value;

use crate::{config::Config, resolver::Lang};

use super::{rule_for, ProxyError};

const MAX_HTML_BYTES: usize = 512 * 1024;
const MAX_SCRIPT_BYTES: usize = 512 * 1024;
const MAX_JSON_BYTES: usize = 256 * 1024;
const MAX_SCRIPTS: usize = 12;
const EMBED_UA: &str = "Mozilla/5.0";

type Aes256CbcDec = cbc::Decryptor<Aes256>;

pub async fn resolve_embed(
    http: &Client,
    config: &Config,
    provider: &str,
    embed_url: &str,
    lang: Lang,
) -> Result<String, ProxyError> {
    let page = Url::parse(embed_url)
        .map_err(|_| ProxyError::NotPlayable("The embed source is not a valid URL.".into()))?;
    if !matches!(page.scheme(), "http" | "https") {
        return Err(ProxyError::NotPlayable("The embed source must be an http(s) URL.".into()));
    }
    let origin = page.origin().ascii_serialization();
    let html = fetch_text(http, config, provider, &page, &origin, false, MAX_HTML_BYTES).await?;
    if let Some(direct) = first_playlist_url(&html, &page) {
        return Ok(with_audio_type(direct, lang));
    }
    let episode_id = player_id(&html).ok_or_else(|| {
        ProxyError::NotPlayable("Media-Svc could not find a playable stream in this embed player.".into())
    })?;
    let payload = fetch_sources(http, config, provider, &page, &origin, &episode_id).await?;
    let sources = sources_value(http, config, provider, &page, &origin, &html, &payload).await?;
    let file = source_file(&sources).ok_or_else(|| {
        ProxyError::NotPlayable("The embed player did not return a stream URL.".into())
    })?;
    let resolved = page.join(&file).map_err(|_| {
        ProxyError::NotPlayable("The embed player returned an invalid stream URL.".into())
    })?;
    if !matches!(resolved.scheme(), "http" | "https") {
        return Err(ProxyError::NotPlayable("The embed stream must be an http(s) URL.".into()));
    }
    Ok(with_audio_type(resolved.to_string(), lang))
}

async fn fetch_sources(
    http: &Client,
    config: &Config,
    provider: &str,
    page: &Url,
    origin: &str,
    episode_id: &str,
) -> Result<Value, ProxyError> {
    let mut last = ProxyError::NotPlayable("Could not load stream sources from the embed player.".into());
    for path in ["stream/getSourcesNew", "stream/getSources"] {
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

async fn sources_value(
    http: &Client,
    config: &Config,
    provider: &str,
    page: &Url,
    origin: &str,
    html: &str,
    payload: &Value,
) -> Result<Value, ProxyError> {
    if let Some(sources) = payload.get("sources") {
        return Ok(sources.clone());
    }
    let Some(enc) = payload.get("enc").and_then(Value::as_str) else {
        return Err(ProxyError::NotPlayable("The embed player did not return stream sources.".into()));
    };
    let (key, iv) = encryption_keys(http, config, provider, page, origin, html).await?;
    let plain = decrypt_sources(enc, &key, &iv)?;
    serde_json::from_slice(&plain)
        .map_err(|_| ProxyError::Rejected("The embed player returned sources Media-Svc could not read.".into()))
}

async fn encryption_keys(
    http: &Client,
    config: &Config,
    provider: &str,
    page: &Url,
    origin: &str,
    html: &str,
) -> Result<(String, String), ProxyError> {
    if let Some(keys) = keys_in(html) {
        return Ok(keys);
    }
    let mut fetched = 0;
    for src in script_srcs(html) {
        let Ok(url) = page.join(&src) else { continue };
        if url.origin().ascii_serialization() != origin {
            continue;
        }
        if fetched >= MAX_SCRIPTS {
            break;
        }
        fetched += 1;
        let Ok(script) = fetch_text(http, config, provider, &url, origin, false, MAX_SCRIPT_BYTES).await else {
            continue;
        };
        if let Some(keys) = keys_in(&script) {
            return Ok(keys);
        }
    }
    Err(ProxyError::NotPlayable(
        "Media-Svc could not read the embed player's source keys.".into(),
    ))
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
    let scope = html
        .find("megaplay-player")
        .map(|at| &html[at..html.len().min(at + 400)])
        .unwrap_or(html);
    attr_value(scope, "data-id")
        .or_else(|| attr_value(scope, "data-realid"))
        .or_else(|| attr_value(html, "data-id"))
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

fn attr_value(html: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = html.find(&needle)? + needle.len();
    let end = html[start..].find('"')? + start;
    Some(html[start..end].to_owned())
}

fn script_srcs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<script") {
        rest = &rest[at + 7..];
        let Some(tag_end) = rest.find('>') else { break };
        let tag = &rest[..tag_end];
        if let Some(src) = attr_value(tag, "src") {
            out.push(src);
        }
        rest = &rest[tag_end + 1..];
    }
    out
}

fn keys_in(text: &str) -> Option<(String, String)> {
    Some((quoted_after(text, "SOURCE_ENC_KEY=")?, quoted_after(text, "SOURCE_ENC_IV=")?))
}

fn quoted_after(text: &str, marker: &str) -> Option<String> {
    let start = text.find(marker)? + marker.len();
    let rest = text[start..].trim_start();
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

fn source_file(sources: &Value) -> Option<String> {
    if let Some(file) = sources.get("file").and_then(Value::as_str) {
        return Some(file.to_owned());
    }
    if let Some(file) = sources.as_str() {
        return Some(file.to_owned());
    }
    sources.as_array()?.iter().find_map(|item| {
        item.get("file")
            .and_then(Value::as_str)
            .or_else(|| item.as_str())
            .map(str::to_owned)
    })
}

fn first_playlist_url(html: &str, page: &Url) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let at = lower.find(".m3u8")?;
    let start = html[..at].rfind(|c: char| c == '"' || c == '\'' || c.is_whitespace())?;
    let end = html[at..].find(|c: char| c == '"' || c == '\'' || c.is_whitespace()).unwrap_or(html.len() - at);
    let raw = html[start + 1..at + end].trim();
    let url = page.join(raw).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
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
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use cbc::cipher::{BlockEncryptMut, KeyIvInit};

    type Aes256CbcEnc = cbc::Encryptor<Aes256>;

    #[test]
    fn reads_player_id_and_keys() {
        let html = r#"<div id="megaplay-player" data-id="104103" data-realid="12352"></div>
            <script src="/lib/e1-player.min.js"></script>"#;
        assert_eq!(player_id(html).as_deref(), Some("104103"));
        assert_eq!(script_srcs(html), vec!["/lib/e1-player.min.js"]);
        let script = r#"const SOURCE_ENC_KEY="i?LMTAx0Q6,:}50U",SOURCE_ENC_IV="W0;27ToaUpl_P%'c";"#;
        assert_eq!(
            keys_in(script),
            Some(("i?LMTAx0Q6,:}50U".into(), "W0;27ToaUpl_P%'c".into()))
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
}

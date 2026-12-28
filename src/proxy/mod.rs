//! Header-injecting stream relay with HLS playlist rewrite.

mod embed;
mod hls;
mod token;

use std::{
    path::Path,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode},
};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use reqwest::{redirect::Policy, Client, Url};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::{Config, ProviderRule, DIRECT_PROVIDER};
pub use embed::{resolve_embed, resolve_embed_playback, EmbedPlayback, SkipRange};
pub use hls::{looks_like_playlist, rewrite_playlist};
pub use token::{Ticket, Tokens};

const MAX_PLAYLIST_BYTES: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

const FORWARD: &[header::HeaderName] = &[
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::ACCEPT_RANGES,
    header::ETAG,
    header::LAST_MODIFIED,
];

#[derive(Clone)]
pub struct Proxy {
    http: Client,
    relays: std::sync::Arc<Semaphore>,
    tokens: Tokens,
    timeout: Duration,
}

#[derive(Debug)]
pub enum ProxyError {
    Busy,
    Timeout,
    Unavailable(String),
    Rejected(String),
    BadToken(&'static str),
    NotPlayable(String),
}

pub enum Relay {
    Playlist { final_url: Url, body: String },
    Body { status: StatusCode, headers: HeaderMap, body: Body },
}

pub struct Probe {
    pub status: u16,
    pub content_type: Option<String>,
    pub kind: &'static str,
    pub final_url: String,
}

impl Proxy {
    pub fn open(config: &Config, data_dir: &Path) -> Result<Self, String> {
        let timeout = Duration::from_secs(config.proxy.request_timeout_secs);
        let http = Client::builder()
            .connect_timeout(timeout.min(Duration::from_secs(10)))
            .read_timeout(timeout)
            .redirect(Policy::limited(MAX_REDIRECTS))
            .user_agent(concat!("Media-Svc/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("cannot create proxy HTTP client: {e}"))?;
        Ok(Self {
            http,
            relays: std::sync::Arc::new(Semaphore::new(config.proxy.max_concurrent_relays)),
            tokens: Tokens::open(data_dir)?,
            timeout,
        })
    }

    pub fn issue_segment(&self, provider: &str, url: &Url) -> String {
        format!("/api/stream/segment?token={}", self.tokens.issue(provider, url.as_str()))
    }

    pub fn verify_segment(&self, token: &str) -> Result<Ticket, ProxyError> {
        self.tokens.verify(token).map_err(ProxyError::BadToken)
    }

    pub fn timeout_secs(&self) -> u64 {
        self.timeout.as_secs()
    }

    pub async fn resolve_embed(
        &self,
        config: &Config,
        provider: &str,
        embed_url: &str,
        lang: crate::resolver::Lang,
    ) -> Result<String, ProxyError> {
        resolve_embed(&self.http, config, provider, embed_url, lang).await
    }

    pub async fn resolve_embed_playback(
        &self,
        config: &Config,
        provider: &str,
        embed_url: &str,
        lang: crate::resolver::Lang,
    ) -> Result<EmbedPlayback, ProxyError> {
        resolve_embed_playback(&self.http, config, provider, embed_url, lang).await
    }

    /// Fetches `url` with the provider's headers. Playlists are buffered; media is streamed.
    pub async fn relay(
        &self,
        config: &Config,
        provider: &str,
        url: &Url,
        range: Option<&str>,
        if_range: Option<&str>,
    ) -> Result<Relay, ProxyError> {
        let permit = self.acquire()?;
        // Playlists must be fetched whole: browsers often Range-request the
        // manifest URL, and a partial body would skip URI rewrite.
        let playlist_url = looks_like_playlist(url, None, &[]);
        let mut response = self
            .send(
                config,
                provider,
                url,
                if playlist_url { None } else { range },
                if playlist_url { None } else { if_range },
            )
            .await?;
        let mut status = response.status();
        if !status.is_success() {
            return Err(ProxyError::Rejected(format!("upstream returned {status}")));
        }
        let mut final_url = response.url().clone();
        let content_type = header_str(response.headers(), header::CONTENT_TYPE);
        if looks_like_playlist(&final_url, content_type.as_deref(), &[]) {
            if range.is_some() && !playlist_url {
                drop(response);
                response = self.send(config, provider, url, None, None).await?;
                status = response.status();
                if !status.is_success() {
                    return Err(ProxyError::Rejected(format!("upstream returned {status}")));
                }
                final_url = response.url().clone();
            }
            let body = read_playlist(response).await?;
            return Ok(Relay::Playlist { final_url, body });
        }

        let headers = response.headers().clone();
        let mut stream = response.bytes_stream();
        let first = match stream.next().await {
            Some(Ok(chunk)) => chunk,
            Some(Err(e)) => return Err(classify(e)),
            None => Bytes::new(),
        };
        if looks_like_playlist(&final_url, content_type.as_deref(), &first) {
            let body = if range.is_some() {
                drop(stream);
                let response = self.send(config, provider, url, None, None).await?;
                if !response.status().is_success() {
                    return Err(ProxyError::Rejected(format!("upstream returned {}", response.status())));
                }
                final_url = response.url().clone();
                read_playlist(response).await?
            } else {
                finish_playlist(first, stream).await?
            };
            return Ok(Relay::Playlist { final_url, body });
        }

        let body = Body::from_stream(HoldPermit {
            inner: Box::pin(
                futures_util::stream::once(async move { Ok::<_, std::io::Error>(first) })
                    .chain(stream.map(|chunk| chunk.map_err(|e| std::io::Error::other(e.without_url())))),
            ),
            _permit: permit,
        });
        Ok(Relay::Body { status: map_status(status), headers: filter_headers(&headers), body })
    }

    /// Fetches just enough to classify the source, for the diagnostics panel.
    pub async fn probe(&self, config: &Config, provider: &str, url: &Url) -> Result<Probe, ProxyError> {
        let _permit = self.acquire()?;
        let response = self.send(config, provider, url, None, None).await?;
        let status = response.status();
        let final_url = response.url().clone();
        let content_type = header_str(response.headers(), header::CONTENT_TYPE);
        if !status.is_success() {
            return Ok(Probe {
                status: status.as_u16(),
                content_type,
                kind: "error",
                final_url: final_url.to_string(),
            });
        }
        let mut stream = response.bytes_stream();
        let first = match stream.next().await {
            Some(Ok(chunk)) => chunk,
            Some(Err(e)) => return Err(classify(e)),
            None => Bytes::new(),
        };
        let kind = if looks_like_playlist(&final_url, content_type.as_deref(), &first) { "hls" } else { "file" };
        Ok(Probe {
            status: status.as_u16(),
            content_type,
            kind,
            final_url: final_url.to_string(),
        })
    }

    fn acquire(&self) -> Result<OwnedSemaphorePermit, ProxyError> {
        self.relays.clone().try_acquire_owned().map_err(|_| ProxyError::Busy)
    }

    async fn send(
        &self,
        config: &Config,
        provider: &str,
        url: &Url,
        range: Option<&str>,
        if_range: Option<&str>,
    ) -> Result<reqwest::Response, ProxyError> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(ProxyError::NotPlayable("Only http(s) sources can be proxied.".into()));
        }
        let mut request = self.http.get(url.clone()).header(header::ACCEPT_ENCODING, "identity");
        if let Some(rule) = rule_for(config, provider)? {
            request = apply_rule(request, rule);
        }
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        if let Some(if_range) = if_range {
            request = request.header(header::IF_RANGE, if_range);
        }
        request.send().await.map_err(classify)
    }
}

pub fn playable_url(config: &Config, source: &crate::resolver::MediaRef) -> Result<Url, ProxyError> {
    if source.kind != crate::resolver::RefKind::Url {
        return Err(ProxyError::NotPlayable(
            "This source is a provider ID. Attach a direct URL to play it in v1.".into(),
        ));
    }
    let url = Url::parse(&source.value)
        .map_err(|_| ProxyError::NotPlayable("The attached source is not a valid URL.".into()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProxyError::NotPlayable("The attached source must be an http(s) URL.".into()));
    }
    if let Some(rule) = config.providers.get(&source.provider) {
        if let Some(host) = url.host_str() {
            if !rule.allows_host(host) {
                return Err(ProxyError::NotPlayable(format!(
                    "'{host}' is not in allowed_hosts for provider '{}'.",
                    source.provider
                )));
            }
        }
    } else if source.provider != DIRECT_PROVIDER {
        return Err(ProxyError::NotPlayable(format!(
            "Provider '{}' is not in the config file.",
            source.provider
        )));
    }
    Ok(url)
}

pub fn headers_applied(config: &Config, provider: &str) -> serde_json::Value {
    match config.providers.get(provider) {
        Some(rule) => serde_json::json!({
            "user_agent": rule.user_agent.is_some(),
            "referer": rule.referer.is_some() || rule.allowed_origin.is_some() || rule.origin.is_some(),
            "origin": rule.origin.is_some() || rule.allowed_origin.is_some(),
        }),
        None => serde_json::json!({ "user_agent": false, "referer": false, "origin": false }),
    }
}

fn rule_for<'a>(config: &'a Config, provider: &str) -> Result<Option<&'a ProviderRule>, ProxyError> {
    if provider == DIRECT_PROVIDER {
        return Ok(None);
    }
    config.providers.get(provider).map(Some).ok_or_else(|| {
        ProxyError::NotPlayable(format!("Provider '{provider}' is not in the config file."))
    })
}

fn apply_rule(mut request: reqwest::RequestBuilder, rule: &ProviderRule) -> reqwest::RequestBuilder {
    if let Some(ua) = &rule.user_agent {
        request = request.header(header::USER_AGENT, ua);
    }
    let referer = rule.referer.as_deref().or(rule.allowed_origin.as_deref()).or(rule.origin.as_deref());
    if let Some(referer) = referer {
        let value = if referer.ends_with('/') { referer.to_owned() } else { format!("{referer}/") };
        request = request.header(header::REFERER, value);
    }
    let origin = rule.origin.as_deref().or(rule.allowed_origin.as_deref());
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    request
}

async fn read_playlist(response: reqwest::Response) -> Result<String, ProxyError> {
    let bytes = response.bytes().await.map_err(classify)?;
    playlist_text(&bytes)
}

async fn finish_playlist(
    first: Bytes,
    mut stream: impl Stream<Item = Result<Bytes, reqwest::Error>> + Unpin,
) -> Result<String, ProxyError> {
    let mut buf = first.to_vec();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(classify)?;
        if buf.len() + chunk.len() > MAX_PLAYLIST_BYTES {
            return Err(ProxyError::Rejected("playlist is larger than 2 MiB".into()));
        }
        buf.extend_from_slice(&chunk);
    }
    playlist_text(&buf)
}

fn playlist_text(bytes: &[u8]) -> Result<String, ProxyError> {
    if bytes.len() > MAX_PLAYLIST_BYTES {
        return Err(ProxyError::Rejected("playlist is larger than 2 MiB".into()));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| ProxyError::Rejected("playlist is not UTF-8".into()))
}

fn classify(e: reqwest::Error) -> ProxyError {
    let e = e.without_url();
    if e.is_timeout() {
        ProxyError::Timeout
    } else {
        ProxyError::Unavailable(e.to_string())
    }
}

fn map_status(status: reqwest::StatusCode) -> StatusCode {
    StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK)
}

fn header_str(headers: &reqwest::header::HeaderMap, name: header::HeaderName) -> Option<String> {
    headers.get(name).and_then(|v| v.to_str().ok()).map(ToOwned::to_owned)
}

/// Copies end-to-end validators and range metadata, and drops hop-by-hop headers.
fn filter_headers(upstream: &reqwest::header::HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in FORWARD {
        if let Some(value) = upstream.get(name.as_str()) {
            if let (Ok(n), Ok(v)) = (
                HeaderName::from_bytes(name.as_str().as_bytes()),
                HeaderValue::from_bytes(value.as_bytes()),
            ) {
                out.insert(n, v);
            }
        }
    }
    out
}

struct HoldPermit {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>,
    _permit: OwnedSemaphorePermit,
}

impl Stream for HoldPermit {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

#[cfg(test)]
mod relay_tests {
    use super::*;
    use axum::{routing::get, Router};

    #[tokio::test]
    async fn rewrites_playlist_and_relays_segment() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let app = Router::new()
                .route(
                    "/index.m3u8",
                    get(|| async {
                        (
                            [("content-type", "application/vnd.apple.mpegurl")],
                            "#EXTM3U\n#EXTINF:1.0,\nseg.ts\n",
                        )
                    }),
                )
                .route("/seg.ts", get(|| async { "segment-bytes" }));
            axum::serve(listener, app).await.unwrap();
        });

        let dir = std::env::temp_dir().join(format!("media-svc-proxy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = Config::parse("[proxy]\nrequest_timeout_secs = 5\nmax_concurrent_relays = 4", |_| None).unwrap();
        let proxy = Proxy::open(&config, &dir).unwrap();
        let url = Url::parse(&format!("http://{addr}/index.m3u8")).unwrap();

        let rewritten = match proxy.relay(&config, "direct", &url, None, None).await.unwrap() {
            Relay::Playlist { final_url, body } => {
                rewrite_playlist(&body, &final_url, |t| proxy.issue_segment("direct", t)).unwrap()
            }
            Relay::Body { .. } => panic!("expected a playlist"),
        };
        assert!(rewritten.contains("/api/stream/segment?token="));
        let token = rewritten.split("token=").nth(1).unwrap().trim();
        let ticket = proxy.verify_segment(token).unwrap();
        let seg = Url::parse(&ticket.url).unwrap();
        match proxy.relay(&config, &ticket.provider, &seg, None, None).await.unwrap() {
            Relay::Body { body, .. } => {
                let bytes = axum::body::to_bytes(body, 1024).await.unwrap();
                assert_eq!(&bytes[..], b"segment-bytes");
            }
            Relay::Playlist { .. } => panic!("segment should not be treated as a playlist"),
        }
        match proxy.relay(&config, "direct", &url, Some("bytes=0-"), None).await.unwrap() {
            Relay::Playlist { body, .. } => assert!(body.contains("seg.ts")),
            Relay::Body { .. } => panic!("a Range request must still rewrite playlists"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

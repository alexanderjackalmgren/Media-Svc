//! Download and stage Media-Svc builds from public GitHub releases.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const REPO: &str = "alexanderjackalmgren/Media-Svc";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GIT_SHA: &str = env!("MEDIA_SVC_GIT_SHA");

const API: &str = "https://api.github.com";

#[derive(Debug, Clone)]
pub struct AvailableBuild {
    pub commit: String,
    pub download_url: String,
    pub sha256: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    target_commitish: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

pub fn current_commit() -> &'static str {
    GIT_SHA
}

pub fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("media-svc-windows-amd64.exe"),
        ("linux", "x86_64") => Some("media-svc-linux-amd64"),
        ("linux", "aarch64") => Some("media-svc-linux-arm64"),
        _ => None,
    }
}

pub fn running_in_docker() -> bool {
    Path::new("/.dockerenv").exists()
}

/// Starts a replacement process, unless Docker will restart the container after exit.
pub fn schedule_restart() {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        if let Err(error) = restart_process() {
            tracing::error!(%error, "media-svc restart failed");
            return;
        }
        std::process::exit(0);
    });
}

fn restart_process() -> Result<(), String> {
    if running_in_docker() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|_| "Cannot find the running Media-Svc program.".to_string())?;
    let mut command = std::process::Command::new(&exe);
    command.args(std::env::args().skip(1));
    command
        .spawn()
        .map_err(|_| "Media-Svc could not restart. Start it again.".to_string())?;
    Ok(())
}

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("Media-Svc/{VERSION}"))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("cannot create update client: {e}"))
}

pub async fn latest_build(client: &reqwest::Client) -> Result<AvailableBuild, String> {
    let want = asset_name().ok_or_else(|| {
        "This device does not have a published Media-Svc build yet.".to_string()
    })?;
    let response = github(client, &format!("/repos/{REPO}/releases/latest"))
        .send()
        .await
        .map_err(|_| "Could not check for updates. Try again in a moment.".to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("No Media-Svc release is published yet.".into());
    }
    if !response.status().is_success() {
        tracing::warn!(status = %response.status(), "update source could not list releases");
        return Err("Could not check for updates. Try again in a moment.".into());
    }
    let release: Release = response
        .json()
        .await
        .map_err(|_| "Could not check for updates. Try again in a moment.".to_string())?;
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == want)
        .ok_or_else(|| "No Media-Svc build is published for this device yet.".to_string())?;
    let sha256 = match release.assets.iter().find(|asset| asset.name == "SHA256SUMS") {
        Some(sums) => checksum_for(client, &sums.browser_download_url, want).await?,
        None => None,
    };
    Ok(AvailableBuild {
        commit: release_commit(&release),
        download_url: asset.browser_download_url.clone(),
        sha256,
    })
}

pub fn update_available(build: &AvailableBuild) -> bool {
    let current = current_commit();
    current == "unknown" || !same_commit(&build.commit, current)
}

pub async fn download_build(client: &reqwest::Client, build: &AvailableBuild) -> Result<Vec<u8>, String> {
    let response = client
        .get(&build.download_url)
        .send()
        .await
        .map_err(|_| "Could not download the update. Try again in a moment.".to_string())?;
    if !response.status().is_success() {
        tracing::warn!(status = %response.status(), "update download failed");
        return Err("Could not download the update. Try again in a moment.".into());
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "The Media-Svc download was interrupted.".to_string())?;
    if let Some(expected) = &build.sha256 {
        let actual = hex_sha256(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err("The downloaded Media-Svc program did not match its checksum.".into());
        }
    }
    validate_binary(&bytes)?;
    Ok(bytes.to_vec())
}

pub fn stage_binary(bytes: &[u8]) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|_| "Cannot find the running Media-Svc program.".to_string())?;
    let staged = staged_path(&exe);
    std::fs::write(&staged, bytes).map_err(|_| "Cannot save the downloaded Media-Svc program.".to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&staged)
            .map_err(|_| "Cannot save the downloaded Media-Svc program.".to_string())?
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&staged, permissions)
            .map_err(|_| "Cannot save the downloaded Media-Svc program.".to_string())?;
    }
    Ok(staged)
}

pub fn apply_staged_update() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|_| "Cannot find the running Media-Svc program.".to_string())?;
    let staged = staged_path(&exe);
    if !staged.exists() {
        return Err("No downloaded Media-Svc update is ready.".into());
    }
    let backup = backup_path(&exe);
    let _ = std::fs::remove_file(&backup);
    std::fs::rename(&exe, &backup).map_err(|_| "Cannot replace the running Media-Svc program.".to_string())?;
    if let Err(error) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::rename(&backup, &exe);
        return Err(format!("Cannot install the downloaded Media-Svc program: {error}"));
    }
    let mut command = std::process::Command::new(&exe);
    command.args(std::env::args().skip(1));
    command
        .spawn()
        .map_err(|_| "The update was installed, but Media-Svc could not restart. Start it again.".to_string())?;
    Ok(())
}

fn release_commit(release: &Release) -> String {
    release
        .tag_name
        .strip_prefix("build-")
        .filter(|value| !value.is_empty())
        .unwrap_or(release.target_commitish.as_str())
        .to_string()
}

fn same_commit(left: &str, right: &str) -> bool {
    let left = left.trim();
    let right = right.trim();
    !left.is_empty() && !right.is_empty() && (left.starts_with(right) || right.starts_with(left))
}

async fn checksum_for(client: &reqwest::Client, url: &str, asset: &str) -> Result<Option<String>, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "Could not check for updates. Try again in a moment.".to_string())?;
    if !response.status().is_success() {
        return Ok(None);
    }
    let text = response
        .text()
        .await
        .map_err(|_| "Could not check for updates. Try again in a moment.".to_string())?;
    Ok(parse_checksum(&text, asset))
}

fn parse_checksum(text: &str, asset: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == asset && hash.len() == 64).then(|| hash.to_string())
    })
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn staged_path(exe: &Path) -> PathBuf {
    exe.with_extension(if cfg!(windows) { "exe.update" } else { "update" })
}

fn backup_path(exe: &Path) -> PathBuf {
    exe.with_extension(if cfg!(windows) { "exe.bak" } else { "bak" })
}

fn validate_binary(bytes: &[u8]) -> Result<(), String> {
    let ok = if cfg!(windows) {
        bytes.starts_with(b"MZ")
    } else {
        bytes.starts_with(b"\x7fELF")
    };
    if ok {
        Ok(())
    } else {
        Err("The downloaded file is not a Media-Svc program for this device.".into())
    }
}

fn github(client: &reqwest::Client, path: &str) -> reqwest::RequestBuilder {
    client
        .get(format!("{API}{path}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_release_checksum_line() {
        let text = "abc\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  media-svc-windows-amd64.exe\n";
        assert_eq!(
            parse_checksum(text, "media-svc-windows-amd64.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn matching_commit_is_not_an_update() {
        let build = AvailableBuild {
            commit: current_commit().into(),
            download_url: String::new(),
            sha256: None,
        };
        if current_commit() == "unknown" {
            assert!(update_available(&build));
        } else {
            assert!(!update_available(&build));
        }
        assert!(update_available(&AvailableBuild {
            commit: "ffffffffffffffffffffffffffffffffffffffff".into(),
            ..build
        }));
    }
}

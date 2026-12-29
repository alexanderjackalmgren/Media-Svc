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
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    published_at: Option<String>,
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone)]
pub struct ListedRelease {
    pub tag: String,
    pub commit: String,
    pub published_at: Option<String>,
    pub current: bool,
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

const DOCKER_IMAGE_BIN: &str = "/usr/local/bin/media-svc";

pub fn docker_data_dir() -> PathBuf {
    std::env::var_os("MEDIA_SVC_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data"))
}

/// Starts the saved Docker update when it still matches this image.
pub fn exec_docker_overlay() {
    if !running_in_docker() || std::env::var_os("MEDIA_SVC_SKIP_OVERLAY").is_some() {
        return;
    }
    let overlay = docker_data_dir().join("media-svc");
    let current = std::env::current_exe().ok();
    if current.as_deref() == Some(overlay.as_path()) {
        return;
    }
    let Some(overlay) = docker_overlay_to_run(&docker_data_dir(), Path::new(DOCKER_IMAGE_BIN)) else {
        return;
    };
    if current.as_deref() != Some(overlay.as_path()) {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let error = std::process::Command::new(&overlay).args(std::env::args().skip(1)).exec();
            eprintln!("media-svc: saved Docker update could not start: {error}");
        }
    }
}

fn docker_overlay_to_run(data_dir: &Path, image_bin: &Path) -> Option<PathBuf> {
    let overlay = data_dir.join("media-svc");
    let base = std::fs::read_to_string(data_dir.join("media-svc.base")).ok()?;
    if !overlay.is_file() || !overlay_matches_image(image_bin, base.trim()) {
        return None;
    }
    overlay_starts(&overlay).then_some(overlay)
}

fn overlay_matches_image(image_bin: &Path, base_hash: &str) -> bool {
    file_sha256(image_bin).is_ok_and(|hash| hash.eq_ignore_ascii_case(base_hash))
}

fn overlay_starts(path: &Path) -> bool {
    std::process::Command::new(path)
        .arg("--commit")
        .env("MEDIA_SVC_SKIP_OVERLAY", "1")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn file_sha256(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|_| "Cannot read the Media-Svc program.".to_string())?;
    Ok(hex_sha256(&bytes))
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
    let release = fetch_release(client, &format!("/repos/{REPO}/releases/latest")).await?;
    build_from_release(client, &release).await
}

pub async fn recent_releases(client: &reqwest::Client) -> Result<Vec<ListedRelease>, String> {
    let response = github(client, &format!("/repos/{REPO}/releases?per_page=30"))
        .send()
        .await
        .map_err(|_| "Could not load recent releases. Try again in a moment.".to_string())?;
    if !response.status().is_success() {
        tracing::warn!(status = %response.status(), "update source could not list releases");
        return Err("Could not load recent releases. Try again in a moment.".into());
    }
    let releases: Vec<Release> = response
        .json()
        .await
        .map_err(|_| "Could not load recent releases. Try again in a moment.".to_string())?;
    Ok(select_recent_releases(releases, current_commit()))
}

fn select_recent_releases(releases: Vec<Release>, current: &str) -> Vec<ListedRelease> {
    let mut listed: Vec<ListedRelease> = releases
        .into_iter()
        .filter(|release| !release.draft && valid_release_tag(&release.tag_name))
        .map(|release| {
            let commit = release_commit(&release);
            ListedRelease {
                current: same_commit(current, &commit),
                tag: release.tag_name,
                commit,
                published_at: release.published_at,
            }
        })
        .collect();
    listed.sort_by(|left, right| right.published_at.cmp(&left.published_at));
    listed.truncate(5);
    listed
}

pub async fn build_for_tag(client: &reqwest::Client, tag: &str) -> Result<AvailableBuild, String> {
    if !valid_release_tag(tag) {
        return Err("That release name is not a Media-Svc build.".into());
    }
    let release = fetch_release(client, &format!("/repos/{REPO}/releases/tags/{tag}")).await?;
    build_from_release(client, &release).await
}

pub fn valid_release_tag(tag: &str) -> bool {
    tag.strip_prefix("build-")
        .is_some_and(|sha| sha.len() == 12 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

async fn fetch_release(client: &reqwest::Client, path: &str) -> Result<Release, String> {
    let response = github(client, path)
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
    response
        .json()
        .await
        .map_err(|_| "Could not check for updates. Try again in a moment.".to_string())
}

async fn build_from_release(client: &reqwest::Client, release: &Release) -> Result<AvailableBuild, String> {
    let want = asset_name().ok_or_else(|| {
        "This device does not have a published Media-Svc build yet.".to_string()
    })?;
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
        commit: release_commit(release),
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
    if running_in_docker() {
        return stage_docker_binary(bytes, &docker_data_dir());
    }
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
    if running_in_docker() {
        return apply_docker_update(&docker_data_dir(), Path::new(DOCKER_IMAGE_BIN));
    }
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

fn stage_docker_binary(bytes: &[u8], data_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(data_dir).map_err(|_| "Cannot save the downloaded Media-Svc program.".to_string())?;
    let staged = data_dir.join("media-svc.part");
    std::fs::write(&staged, bytes).map_err(|_| "Cannot save the downloaded Media-Svc program.".to_string())?;
    set_executable(&staged)?;
    if !overlay_starts(&staged) {
        let _ = std::fs::remove_file(&staged);
        return Err("The downloaded Media-Svc program did not start.".into());
    }
    Ok(staged)
}

fn apply_docker_update(data_dir: &Path, image_bin: &Path) -> Result<(), String> {
    let staged = data_dir.join("media-svc.part");
    if !staged.exists() {
        return Err("No downloaded Media-Svc update is ready.".into());
    }
    let overlay = data_dir.join("media-svc");
    let backup = data_dir.join("media-svc.bak");
    let _ = std::fs::remove_file(&backup);
    if overlay.exists() {
        std::fs::rename(&overlay, &backup).map_err(|_| "Cannot replace the saved Media-Svc program.".to_string())?;
    }
    if let Err(error) = std::fs::rename(&staged, &overlay) {
        let _ = std::fs::rename(&backup, &overlay);
        return Err(format!("Cannot install the downloaded Media-Svc program: {error}"));
    }
    let base = file_sha256(image_bin)?;
    std::fs::write(data_dir.join("media-svc.base"), base)
        .map_err(|_| "Cannot save the Docker update marker.".to_string())?;
    let _ = std::fs::remove_file(&backup);
    Ok(())
}

fn set_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(path)
            .map_err(|_| "Cannot save the downloaded Media-Svc program.".to_string())?
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions)
            .map_err(|_| "Cannot save the downloaded Media-Svc program.".to_string())?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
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
    fn release_tags_are_build_commits() {
        assert!(valid_release_tag("build-d3b4c01e8e8f"));
        assert!(!valid_release_tag("latest"));
        assert!(!valid_release_tag("build-not-a-commit"));
        assert!(!valid_release_tag("build-d3b4c01e8e8"));
    }

    fn sample_release(tag: &str, published_at: &str, draft: bool) -> Release {
        Release {
            tag_name: tag.into(),
            target_commitish: "main".into(),
            draft,
            published_at: Some(published_at.into()),
            assets: Vec::new(),
        }
    }

    #[test]
    fn recent_releases_are_the_newest_five_published_builds() {
        let releases = vec![
            sample_release("build-e4ec0f6d99a6", "2026-12-28T09:21:16Z", false),
            sample_release("latest", "2026-12-29T18:00:00Z", false),
            sample_release("build-e072b37c0e68", "2026-12-29T16:26:20Z", false),
            sample_release("build-d3b4c01e8e8f", "2026-12-28T12:06:41Z", true),
            sample_release("build-1790a938212b", "2026-12-28T12:03:00Z", false),
            sample_release("build-5884523c0b24", "2026-12-28T09:29:19Z", false),
            sample_release("build-979f534eb21b", "2026-12-28T00:09:49Z", false),
            sample_release("build-e368361306fa", "2026-12-27T23:51:16Z", false),
        ];
        let listed = select_recent_releases(releases, "e072b37c0e68");
        let tags: Vec<_> = listed.iter().map(|release| release.tag.as_str()).collect();
        assert_eq!(
            tags,
            [
                "build-e072b37c0e68",
                "build-1790a938212b",
                "build-5884523c0b24",
                "build-e4ec0f6d99a6",
                "build-979f534eb21b",
            ]
        );
        assert!(listed[0].current);
        assert!(!listed[1].current);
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

    #[test]
    fn docker_overlay_runs_only_for_the_same_image() {
        let dir = std::env::temp_dir().join(format!("media-svc-overlay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("image-bin");
        std::fs::write(&image, b"image-binary").unwrap();
        let hash = file_sha256(&image).unwrap();
        std::fs::write(dir.join("media-svc"), b"overlay").unwrap();
        std::fs::write(dir.join("media-svc.base"), &hash).unwrap();
        assert!(overlay_matches_image(&image, &hash));
        assert!(!overlay_matches_image(&image, "00"));
        std::fs::write(&image, b"rebuilt-image").unwrap();
        assert!(!overlay_matches_image(&image, &hash));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

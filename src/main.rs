mod anilist;
mod config;
mod db;
mod firewall;
mod mdns;
mod password;
mod secrets;
mod totp;
mod proxy;
mod resolver;
mod sync;
mod update;
mod web;

use std::{path::PathBuf, process::ExitCode, sync::Arc};

use tracing::info;
use tracing_subscriber::EnvFilter;

const DEFAULT_CONFIG: &str = "config.toml";
const USAGE: &str = "\
Usage: media-svc [--config PATH] [--check-config] [--allow-lan-firewall]

  --config PATH         Config file (default: ./config.toml if it exists)
  --check-config        Validate the configuration and exit
  --allow-lan-firewall  Allow other devices to reach Media-Svc, then exit
  --version        Print the version
  --commit         Print the build commit
  --help           Print this help

Log level is set with RUST_LOG (default: info).";

struct Args {
    config: Option<PathBuf>,
    check_only: bool,
    allow_firewall: bool,
    firewall_port: Option<u16>,
}

#[tokio::main]
async fn main() -> ExitCode {
    update::exec_docker_overlay();
    let mut args = Args { config: None, check_only: false, allow_firewall: false, firewall_port: None };
    let mut argv = std::env::args().skip(1).peekable();
    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "--config" => match argv.next() {
                Some(path) => args.config = Some(path.into()),
                None => return usage_error("--config needs a path"),
            },
            "--check-config" => args.check_only = true,
            "--allow-lan-firewall" => {
                args.allow_firewall = true;
                if argv.peek().is_some_and(|value| value.parse::<u16>().is_ok()) {
                    args.firewall_port = argv.next().and_then(|value| value.parse().ok());
                }
            }
            "--version" => {
                println!("media-svc {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--commit" => {
                println!("{}", update::current_commit());
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return usage_error(&format!("unknown argument '{other}'")),
        }
    }

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("media-svc: {e}");
            ExitCode::FAILURE
        }
    }
}

fn firewall_port(config: &config::Config, explicit: Option<u16>) -> u16 {
    if let Some(port) = explicit {
        return port;
    }
    let (_, config_port) = db::settings::split_bind(&config.server.bind_addr);
    let path = config.server.data_dir.join("media-svc.db");
    let Ok(conn) = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return config_port;
    };
    let saved_port = conn
        .query_row("SELECT value FROM app_settings WHERE key = 'port'", [], |row| row.get::<_, String>(0))
        .ok()
        .and_then(|value| value.parse().ok());
    let seen_bind = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'config_bind_addr'",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok();
    db::settings::port_for_config(saved_port, seen_bind.as_deref(), &config.server.bind_addr)
}

fn console_title(listen_host: &str, port: u16) -> String {
    let ip = if mdns::lan_enabled(listen_host) {
        mdns::lan_ipv4()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".into())
    } else if listen_host.is_empty() {
        "127.0.0.1".into()
    } else {
        listen_host.to_string()
    };
    format!("http://{ip}:{port}")
}

fn set_console_title(title: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = std::ffi::OsStr::new(title).encode_wide().chain(std::iter::once(0)).collect();
        unsafe {
            SetConsoleTitleW(wide.as_ptr());
        }
    }
    #[cfg(not(windows))]
    {
        print!("\x1b]0;{title}\x07");
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleTitleW(title: *const u16) -> i32;
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("media-svc: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

async fn run(args: Args) -> Result<(), String> {
    let (config, config_path) = load_config(args.config)?;
    if args.check_only {
        println!("Configuration OK");
        return Ok(());
    }
    if args.allow_firewall {
        firewall::open_lan_access(firewall_port(&config, args.firewall_port))?;
        println!("Media-Svc can be reached from other devices on this network.");
        return Ok(());
    }

    let data_dir = config.server.data_dir.clone();
    let db = db::Db::open(&data_dir).map_err(|e| format!("cannot open database in {}: {e}", data_dir.display()))?;
    let locks = db::settings::EnvLocks {
        bind: std::env::var_os("MEDIA_SVC_BIND_ADDR").is_some(),
        client_id: std::env::var_os("MEDIA_SVC_ANILIST_CLIENT_ID").is_some(),
        client_secret: std::env::var_os("MEDIA_SVC_ANILIST_CLIENT_SECRET").is_some(),
        redirect: std::env::var_os("MEDIA_SVC_ANILIST_REDIRECT_URI").is_some(),
    };
    absorb_config_secrets(&db, &config, &locks, config_path.as_deref())?;
    let secrets = db.secrets();
    let mut runtime = db
        .call_sync(|c| db::settings::load(c, &config, &secrets))
        .map_err(|e| format!("cannot load saved settings: {e}"))?;
    let bind_from_config = db
        .call_sync(|c| db::settings::sync_config_bind(c, &mut runtime, &config, locks))
        .map_err(|e| format!("cannot apply the config bind address: {e}"))?;
    db::settings::apply_env_locks(&mut runtime, &config, locks);
    if bind_from_config {
        tracing::info!(bind = %runtime.bind_addr(), "using the bind address from the config file");
    }
    if !locks.redirect
        && crate::mdns::lan_enabled(&runtime.bind_host)
        && db::settings::loopback_redirect(&runtime.anilist.redirect_uri)
    {
        let redirect = db::settings::default_redirect_uri(&runtime.bind_host, runtime.port, &runtime.instance_name);
        if let Err(e) = db.call_sync(|c| db::settings::save_redirect(c, &redirect)) {
            return Err(format!("cannot save the AniList return address: {e}"));
        }
        tracing::info!(redirect = %redirect, "AniList return address now uses the LAN address");
        runtime.anilist.redirect_uri = redirect;
    }
    let addr = runtime
        .bind_addr()
        .parse::<std::net::SocketAddr>()
        .map_err(|_| format!("saved bind address '{}' is not IP:PORT", runtime.bind_addr()))?;
    let (listen_host, listen_port) = db::settings::split_bind(&runtime.bind_addr());
    let proxy = proxy::Proxy::open(&config, &data_dir)?;
    let config = Arc::new(config);
    let state = web::AppState {
        resolver: Arc::new(resolver::ChainResolver::new(
            db.clone(),
            config.clone(),
            Arc::new(
                resolver::HttpCatalog::new(db.clone(), config.clone())
                    .map_err(|e| format!("cannot create catalog client: {e}"))?,
            ),
        )),
        anilist: anilist::AniListClient::new().map_err(|e| format!("cannot create HTTP client: {e}"))?,
        proxy,
        settings: Arc::new(std::sync::RwLock::new(runtime)),
        locks,
        listen_host: listen_host.clone(),
        listen_port,
        data_dir: data_dir.clone(),
        config,
        refresh_lock: Arc::default(),
        discover_cache: Arc::default(),
        friends_cache: Arc::default(),
        mdns: Arc::default(),
        credential_retry: Arc::default(),
        db,
    };

    tokio::spawn(sync::run(state.clone()));

    let listener = bind_listener(addr).await?;
    set_console_title(&console_title(&listen_host, listen_port));
    info!(%addr, data_dir = %data_dir.display(), "media-svc listening");
    if mdns::lan_enabled(&listen_host) {
        let port = listen_port;
        std::thread::spawn(move || firewall::ensure_lan_access(port));
        match mdns::Advertiser::start(&state.settings().instance_name, listen_port, mdns::lan_ipv4()) {
            Ok(advertiser) => *state.mdns.lock().unwrap_or_else(|e| e.into_inner()) = Some(advertiser),
            Err(e) => tracing::warn!(error = %e, "LAN discovery is unavailable"),
        }
    }
    if !state.anilist_config().is_configured() {
        info!("AniList client_id/client_secret not set; the library cannot be synced yet");
    }
    axum::serve(listener, web::router(state.clone()))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| format!("server error: {e}"))?;
    if let Some(advertiser) = state.mdns.lock().unwrap_or_else(|e| e.into_inner()).take() {
        advertiser.stop();
    }
    info!("stopped");
    Ok(())
}

/// A missing default file means "use defaults"; a missing explicit one is an error.
fn load_config(path: Option<PathBuf>) -> Result<(config::Config, Option<PathBuf>), String> {
    let explicit = path.is_some();
    let path = path.unwrap_or_else(|| DEFAULT_CONFIG.into());
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !explicit => {
            return config::Config::parse("", |key| std::env::var(key).ok())
                .map(|config| (config, None))
                .map_err(|e| format!("invalid configuration: {e}"));
        }
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let config = config::Config::parse(&text, |key| std::env::var(key).ok())
        .map_err(|e| format!("invalid configuration ({}): {e}", path.display()))?;
    Ok((config, Some(path)))
}

/// Moves AniList credentials out of `config.toml` into encrypted local storage.
fn absorb_config_secrets(
    db: &db::Db,
    config: &config::Config,
    locks: &db::settings::EnvLocks,
    path: Option<&std::path::Path>,
) -> Result<(), String> {
    let file_id = config.anilist.client_id.trim();
    let file_secret = config.anilist.client_secret.trim();
    if file_id.is_empty() && file_secret.is_empty() {
        return Ok(());
    }
    if !locks.client_id || !locks.client_secret {
        let key = db.secrets();
        let client_id = if locks.client_id { String::new() } else { file_id.to_owned() };
        let secret = if locks.client_secret || file_secret.is_empty() {
            None
        } else {
            Some(file_secret.to_owned())
        };
        if !client_id.is_empty() || secret.is_some() {
            let id = if client_id.is_empty() {
                db.call_sync(|c| {
                    db::settings::load(c, config, &key).map(|settings| settings.anilist.client_id)
                })
                .map_err(|e| format!("cannot read saved AniList client id: {e}"))?
            } else {
                client_id
            };
            if !id.is_empty() {
                db.call_sync(|c| db::settings::save_anilist(c, &id, secret.as_deref(), &key))
                    .map_err(|e| format!("cannot store AniList credentials: {e}"))?;
            }
        }
    }
    if let Some(path) = path {
        match scrub_config_credentials(path) {
            Ok(true) => tracing::warn!(
                path = %path.display(),
                "moved AniList credentials out of the config file into encrypted local storage"
            ),
            Ok(false) => {}
            Err(e) => tracing::warn!(
                path = %path.display(),
                error = %e,
                "config file still contains AniList credentials in plain text"
            ),
        }
    }
    Ok(())
}

fn scrub_config_credentials(path: &std::path::Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut changed = false;
    let mut out = String::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("client_id") || trimmed.starts_with("client_secret") {
            let key = trimmed.split('=').next().unwrap_or("").trim();
            let replacement = format!("{key} = \"\"");
            if line.trim() != replacement {
                changed = true;
            }
            out.push_str(&replacement);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    if changed {
        std::fs::write(path, out).map_err(|e| e.to_string())?;
    }
    Ok(changed)
}

async fn bind_listener(addr: std::net::SocketAddr) -> Result<tokio::net::TcpListener, String> {
    let mut last = None;
    for _ in 0..20 {
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => return Ok(listener),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                last = Some(e);
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
            Err(e) => return Err(format!("cannot listen on {addr}: {e}")),
        }
    }
    Err(format!(
        "cannot listen on {addr}: {}. That port is already in use. Change bind_addr in config.toml, for example to 0.0.0.0:8090, then start Media-Svc again.",
        last.map(|e| e.to_string()).unwrap_or_else(|| "address is still in use".into())
    ))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("cannot install SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
    info!("shutting down");
}

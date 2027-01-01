use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use tokio::net::TcpListener;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use ordspel::words::load_words;
use ordspel::{AppState, build_router};

const MAX_CLEANUP_INTERVAL_SECS: u64 = 30;

#[derive(Debug, Parser)]
#[command(name = "ordspel", about = "Ordspel multiplayer server")]
struct Cli {
    /// Address and port to bind the HTTP/WebSocket server to.
    #[arg(long, env = "BIND_ADDR", default_value = "0.0.0.0:3000")]
    bind: SocketAddr,

    /// Optional path to a custom word list file (plain text or JSON array of strings).
    #[arg(long, env = "WORDS_FILE")]
    words: Option<PathBuf>,

    /// Seconds before an empty room (all players disconnected) is removed.
    #[arg(long, env = "EMPTY_ROOM_TTL_SECS", default_value_t = 900)]
    empty_room_ttl_secs: u64,

    /// Seconds before an inactive room is removed.
    #[arg(long, env = "INACTIVE_ROOM_TTL_SECS", default_value_t = 14_400)]
    inactive_room_ttl_secs: u64,

    /// Enable development mode (solo start, free mid-game role/team switching, live web/ assets).
    #[arg(long, env = "DEV_MODE", default_value_t = false)]
    dev: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    let word_list = match load_words(cli.words.as_deref()) {
        Ok(words) => words,
        Err(err) => {
            error!(error = %err, "Failed to load word list");
            return Err(err.into());
        }
    };

    let word_count = word_list.len();
    let state = Arc::new(AppState::with_dev_mode(word_list, cli.dev));
    if cli.dev {
        warn!("DEV mode enabled: solo start, free mid-game role switching, and live web/ reload active");
    }

    let empty_ttl = Duration::from_secs(cli.empty_room_ttl_secs);
    let inactive_ttl = Duration::from_secs(cli.inactive_room_ttl_secs);
    let cleanup_interval = Duration::from_secs(
        (cli.empty_room_ttl_secs.min(cli.inactive_room_ttl_secs) / 2)
            .clamp(1, MAX_CLEANUP_INTERVAL_SECS),
    );

    let cleanup_state = Arc::clone(&state);
    let cleanup_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(cleanup_interval);
        interval.tick().await;
        loop {
            interval.tick().await;
            let removed = cleanup_state
                .rooms
                .cleanup_expired(empty_ttl, inactive_ttl)
                .await;
            if removed > 0 {
                info!(removed, "Completed room cleanup sweep");
            }
        }
    });

    let app = build_router(state);
    let listener = TcpListener::bind(cli.bind).await?;
    let local_addr = listener.local_addr()?;

    info!(
        addr = %local_addr,
        words = word_count,
        dev_mode = cli.dev,
        empty_room_ttl_secs = cli.empty_room_ttl_secs,
        inactive_room_ttl_secs = cli.inactive_room_ttl_secs,
        "Ordspel server listening"
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    cleanup_handle.abort();
    info!("Ordspel server shut down cleanly");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            error!(error = %err, "Failed to install Ctrl+C handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => {
                error!(error = %err, "Failed to install SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            info!("Received SIGINT, shutting down");
        }
        _ = terminate => {
            info!("Received SIGTERM, shutting down");
        }
    }
}

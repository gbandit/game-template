use std::error::Error;
use std::net::{Ipv4Addr, SocketAddr};

use tokio::net::TcpListener;

use replace_with_project::{AppState, app, auth::AuthVerifier, config::Config};

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();

    // The platform stores each line with the time the container runtime
    // wrote it, and `gbandit logs` shows that time, so a timestamp of our own
    // would only show twice.
    tracing_subscriber::fmt()
        .without_time()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "replace_with_project=info,tower_http=info".into()),
        )
        .init();

    // A panic is logged through tracing like every other line, so it carries
    // a level and reaches `gbandit logs backend` as an error.
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::capture();
        tracing::error!(%backtrace, "{info}");
    }));

    if let Err(error) = run().await {
        tracing::error!("backend failed to start: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn Error + Send + Sync>> {
    // reqwest uses whatever TLS provider is installed; ring is the one the
    // rest of the backend's dependencies use too.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = Config::from_env();
    let auth_verifier = AuthVerifier::from_jwks_url(
        &config.auth_issuer,
        &config.auth_audience,
        config.auth_jwks_url,
        reqwest::Client::new(),
    )
    .await
    .map_err(|error| format!("failed to initialize auth verifier: {error}"))?;

    let app = app(AppState { auth_verifier });

    // The `$PORT` the platform injects, which is always 8080.
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 8080));
    tracing::info!("listening on {addr}");

    let listener = TcpListener::bind(addr)
        .await
        .map_err(context("failed to bind listener"))?;

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(context("server error"))?;

    Ok(())
}

/// Says what was being done when `error` happened; `main` logs it once.
fn context<E: Error>(message: &'static str) -> impl FnOnce(E) -> Box<dyn Error + Send + Sync> {
    move |error| format!("{message}: {error}").into()
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    let mut sigterm = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        Ok(sigterm) => sigterm,
        Err(error) => {
            tracing::error!(error = %error, "failed to install SIGTERM handler");
            return;
        }
    };

    tokio::select! {
        _ = ctrl_c => tracing::info!("received SIGINT, shutting down"),
        _ = sigterm.recv() => tracing::info!("received SIGTERM, shutting down"),
    }
}

use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use plintha_engine::{PlayerEngine, PlayerStatus};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use tracing::info;

#[derive(Clone)]
struct AppState {
    engine: Arc<Mutex<PlayerEngine>>,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
    version: &'static str,
}

#[derive(Deserialize)]
struct VolumeRequest {
    volume: u8,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "plintha-server",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn get_status(State(state): State<AppState>) -> Json<PlayerStatus> {
    let engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.status())
}

async fn play(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.play())
}

async fn pause(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.pause())
}

async fn stop(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.stop())
}

async fn set_volume(
    State(state): State<AppState>,
    Json(payload): Json<VolumeRequest>,
) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.set_volume(payload.volume))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "plintha_server=info,tower_http=info".into()),
        )
        .init();

    let state = AppState {
        engine: Arc::new(Mutex::new(PlayerEngine::new())),
    };

    let api = Router::new()
        .route("/health", get(health))
        .route("/status", get(get_status))
        .route("/playback/play", post(play))
        .route("/playback/pause", post(pause))
        .route("/playback/stop", post(stop))
        .route("/volume", post(set_volume));

    let mut app = Router::new()
        .nest("/api", api)
        .with_state(state)
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .layer(TraceLayer::new_for_http());

    let web_dist = PathBuf::from(
        std::env::var("PLINTHA_WEB_DIR").unwrap_or_else(|_| "web/dist".to_string()),
    );
    if web_dist.exists() {
        info!("Serving Web UI from {}", web_dist.display());
        app = app.fallback_service(ServeDir::new(web_dist));
    }

    let addr: SocketAddr = std::env::var("PLINTHA_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8080".to_string())
        .parse()
        .expect("invalid PLINTHA_ADDR");

    info!("plintha-server listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind address");
    axum::serve(listener, app).await.expect("server error");
}

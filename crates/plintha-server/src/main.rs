use axum::{
    extract::State,
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use plintha_engine::{AudioDeviceInfo, EngineError, PlayerEngine, PlayerStatus, TrackInfo};
use rust_embed::Embed;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use tracing::info;

#[derive(Embed)]
#[folder = "../../web/dist"]
struct EmbeddedWebUi;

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

#[derive(Serialize)]
struct LibraryResponse {
    music_dir: String,
    tracks: Vec<TrackInfo>,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

#[derive(Deserialize, Default)]
struct PlayRequest {
    path: Option<String>,
}

#[derive(Deserialize)]
struct VolumeRequest {
    volume: u8,
}

fn map_engine_err(err: EngineError) -> (StatusCode, Json<ErrorResponse>) {
    let code = match err {
        EngineError::EmptyQueue => StatusCode::BAD_REQUEST,
        EngineError::Io(_) => StatusCode::NOT_FOUND,
        EngineError::Decode(_) => StatusCode::UNPROCESSABLE_ENTITY,
        EngineError::AudioOutput(_) => StatusCode::SERVICE_UNAVAILABLE,
    };
    (code, Json(ErrorResponse { error: err.to_string() }))
}

fn resolve_within_music_dir(music_dir: &Path, requested: &str) -> Result<PathBuf, (StatusCode, Json<ErrorResponse>)> {
    let base = music_dir.canonicalize().map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: format!("music directory unavailable: {e}"),
            }),
        )
    })?;
    let target = PathBuf::from(requested).canonicalize().map_err(|e| {
        (
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("track not found: {e}"),
            }),
        )
    })?;
    if !target.starts_with(&base) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ErrorResponse {
                error: "track path must be inside configured music directory".into(),
            }),
        ));
    }
    Ok(target)
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "plintha-server",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn get_status(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.status())
}

async fn list_devices(State(state): State<AppState>) -> Json<Vec<AudioDeviceInfo>> {
    let engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.output_devices())
}

async fn get_library(State(state): State<AppState>) -> Json<LibraryResponse> {
    let engine = state.engine.lock().expect("engine lock poisoned");
    Json(LibraryResponse {
        music_dir: engine.music_dir().display().to_string(),
        tracks: engine.library().to_vec(),
    })
}

async fn rescan_library(State(state): State<AppState>) -> Json<LibraryResponse> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    engine.rescan_library();
    Json(LibraryResponse {
        music_dir: engine.music_dir().display().to_string(),
        tracks: engine.library().to_vec(),
    })
}

async fn play(
    State(state): State<AppState>,
    payload: Option<Json<PlayRequest>>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let req = payload.map(|Json(p)| p).unwrap_or_default();

    let status = if let Some(path_str) = req.path {
        let safe_path = resolve_within_music_dir(engine.music_dir(), &path_str)?;
        engine.play_path(&safe_path).map_err(map_engine_err)?
    } else {
        engine.play().map_err(map_engine_err)?
    };

    Ok(Json(status))
}

async fn pause(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.pause())
}

async fn stop(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.stop())
}

async fn next_track(
    State(state): State<AppState>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    engine.next().map(Json).map_err(map_engine_err)
}

async fn prev_track(
    State(state): State<AppState>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    engine.prev().map(Json).map_err(map_engine_err)
}

async fn set_volume(
    State(state): State<AppState>,
    Json(payload): Json<VolumeRequest>,
) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.set_volume(payload.volume))
}

async fn serve_embedded_ui(uri: Uri) -> Response {
    let req_path = uri.path().trim_start_matches('/');
    let asset_path = if req_path.is_empty() {
        "index.html"
    } else {
        req_path
    };

    if let Some(file) = EmbeddedWebUi::get(asset_path) {
        let mime = mime_guess::from_path(asset_path).first_or_octet_stream();
        return ([(header::CONTENT_TYPE, mime.as_ref())], file.data).into_response();
    }

    if let Some(index) = EmbeddedWebUi::get("index.html") {
        return ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], index.data).into_response();
    }

    (StatusCode::NOT_FOUND, "Web UI not embedded").into_response()
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "plintha_server=info,plintha_engine=info,tower_http=info".into()),
        )
        .init();

    let music_dir = PathBuf::from(
        std::env::var("PLINTHA_MUSIC_DIR").unwrap_or_else(|_| "./music".to_string()),
    );
    info!("Scanning music directory: {}", music_dir.display());
    let engine = PlayerEngine::new(music_dir);
    info!("Discovered {} audio tracks", engine.library().len());

    let state = AppState {
        engine: Arc::new(Mutex::new(engine)),
    };

    let api = Router::new()
        .route("/health", get(health))
        .route("/status", get(get_status))
        .route("/devices", get(list_devices))
        .route("/library", get(get_library))
        .route("/library/rescan", post(rescan_library))
        .route("/playback/play", post(play))
        .route("/playback/pause", post(pause))
        .route("/playback/stop", post(stop))
        .route("/playback/next", post(next_track))
        .route("/playback/prev", post(prev_track))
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

    if let Ok(web_dir) = std::env::var("PLINTHA_WEB_DIR") {
        let path = PathBuf::from(web_dir);
        if path.exists() {
            info!("Serving Web UI from external dir {}", path.display());
            app = app.fallback_service(ServeDir::new(path));
        } else {
            app = app.fallback(serve_embedded_ui);
        }
    } else {
        info!("Serving embedded Web UI");
        app = app.fallback(serve_embedded_ui);
    }

    let addr: SocketAddr = std::env::var("PLINTHA_ADDR")
        .unwrap_or_else(|_| "0.0.0.0:8080".to_string())
        .parse()
        .expect("invalid PLINTHA_ADDR");

    info!("plintha-server listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind address");
    axum::serve(listener, app).await.expect("server error");
}

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path as AxumPath, Query, State,
    },
    http::{header, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use plintha_engine::{
    artwork::{ArtworkSize, ArtworkStore},
    dsp::DspConfig,
    library::{AlbumEntry, BrowseListing, LibraryIndex},
    AudioDeviceInfo, EngineError, PlaybackState, PlayerEngine, PlayerStatus, RepeatMode, TrackInfo,
};
use rust_embed::Embed;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::broadcast;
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
    artwork: Arc<ArtworkStore>,
    library_index: Arc<RwLock<LibraryIndex>>,
    status_tx: broadcast::Sender<PlayerStatus>,
}

impl AppState {
    fn broadcast(&self, status: &PlayerStatus) {
        let _ = self.status_tx.send(status.clone());
    }

    fn prewarm_callback(&self) -> Arc<dyn Fn(u64) + Send + Sync> {
        let engine = Arc::clone(&self.engine);
        let status_tx = self.status_tx.clone();
        Arc::new(move |_version| {
            if let Ok(mut guard) = engine.lock() {
                let status = guard.status();
                let _ = status_tx.send(status);
            }
        })
    }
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

#[derive(Deserialize)]
struct SeekRequest {
    seconds: f64,
}

#[derive(Deserialize)]
struct RepeatRequest {
    mode: RepeatMode,
}

#[derive(Deserialize)]
struct DeviceSelectRequest {
    name: Option<String>,
}

#[derive(Deserialize)]
struct EnqueueRequest {
    path: String,
}

#[derive(Deserialize)]
struct JumpRequest {
    index: usize,
}

#[derive(Deserialize, Default)]
struct BrowseQuery {
    path: Option<String>,
}

#[derive(Deserialize, Default)]
struct ArtworkQuery {
    size: Option<String>,
}

#[derive(Deserialize)]
struct PlayFolderRequest {
    path: String,
    start_track_path: Option<String>,
}

#[derive(Deserialize)]
struct EnqueueFolderRequest {
    path: String,
}

fn map_engine_err(err: EngineError) -> (StatusCode, Json<ErrorResponse>) {
    let code = match err {
        EngineError::EmptyQueue | EngineError::InvalidIndex | EngineError::InvalidPath(_) => {
            StatusCode::BAD_REQUEST
        }
        EngineError::Io(_) => StatusCode::NOT_FOUND,
        EngineError::Decode(_) => StatusCode::UNPROCESSABLE_ENTITY,
        EngineError::AudioOutput(_) => StatusCode::SERVICE_UNAVAILABLE,
    };
    (code, Json(ErrorResponse { error: err.to_string() }))
}

fn resolve_within_music_dir(
    music_dir: &Path,
    requested: &str,
) -> Result<PathBuf, (StatusCode, Json<ErrorResponse>)> {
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

async fn select_device(
    State(state): State<AppState>,
    Json(payload): Json<DeviceSelectRequest>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine
        .set_output_device(payload.name)
        .map_err(map_engine_err)?;
    state.broadcast(&status);
    Ok(Json(status))
}

async fn get_library(State(state): State<AppState>) -> Json<LibraryResponse> {
    let idx = state
        .library_index
        .read()
        .expect("library index lock poisoned");
    Json(LibraryResponse {
        music_dir: idx.music_dir().display().to_string(),
        tracks: idx.tracks().to_vec(),
    })
}

async fn rescan_library(State(state): State<AppState>) -> Json<LibraryResponse> {
    let (music_dir, tracks) = {
        let mut engine = state.engine.lock().expect("engine lock poisoned");
        engine.rescan_library();
        engine.start_artwork_prewarm(Some(state.prewarm_callback()));
        let status = engine.status();
        state.broadcast(&status);
        (engine.music_dir().display().to_string(), engine.library())
    };
    Json(LibraryResponse { music_dir, tracks })
}

async fn browse_library(
    State(state): State<AppState>,
    Query(query): Query<BrowseQuery>,
) -> Result<Json<BrowseListing>, (StatusCode, Json<ErrorResponse>)> {
    let rel = query.path.unwrap_or_default();
    let idx = state
        .library_index
        .read()
        .expect("library index lock poisoned");
    let listing = idx.browse(&rel).map_err(map_engine_err)?;
    Ok(Json(listing))
}

async fn list_albums(State(state): State<AppState>) -> Json<Vec<AlbumEntry>> {
    let idx = state
        .library_index
        .read()
        .expect("library index lock poisoned");
    Json(idx.albums())
}

async fn get_artwork(
    State(state): State<AppState>,
    AxumPath(hash): AxumPath<String>,
    Query(query): Query<ArtworkQuery>,
    headers: HeaderMap,
) -> Response {
    let size = match query.size.as_deref() {
        Some("full") => ArtworkSize::Full,
        _ => ArtworkSize::Thumb,
    };
    let etag = format!("\"{hash}-{}\"", size.as_str());

    if let Some(inm) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
        if inm.trim() == etag {
            return (
                StatusCode::NOT_MODIFIED,
                [
                    (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                    (header::ETAG, etag.as_str()),
                ],
            )
                .into_response();
        }
    }

    match state.artwork.get_cached_bytes(&hash, size) {
        Some(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                (header::ETAG, etag.as_str()),
            ],
            bytes.to_vec(),
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            [(header::CACHE_CONTROL, "public, max-age=60")],
            "Artwork not found",
        )
            .into_response(),
    }
}

async fn play_folder(
    State(state): State<AppState>,
    Json(payload): Json<PlayFolderRequest>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine
        .play_folder(&payload.path, payload.start_track_path.as_deref())
        .map_err(map_engine_err)?;
    state.broadcast(&status);
    Ok(Json(status))
}

async fn enqueue_folder(
    State(state): State<AppState>,
    Json(payload): Json<EnqueueFolderRequest>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    engine
        .enqueue_folder(&payload.path)
        .map_err(map_engine_err)?;
    let status = engine.status();
    state.broadcast(&status);
    Ok(Json(status))
}

async fn get_queue(State(state): State<AppState>) -> Json<Vec<TrackInfo>> {
    let engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.queue().to_vec())
}

async fn enqueue_track(
    State(state): State<AppState>,
    Json(payload): Json<EnqueueRequest>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let safe_path = resolve_within_music_dir(engine.music_dir(), &payload.path)?;
    engine.enqueue_path(&safe_path).map_err(map_engine_err)?;
    let status = engine.status();
    state.broadcast(&status);
    Ok(Json(status))
}

async fn clear_queue(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.clear_queue();
    state.broadcast(&status);
    Json(status)
}

async fn jump_queue(
    State(state): State<AppState>,
    Json(payload): Json<JumpRequest>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.jump_to(payload.index).map_err(map_engine_err)?;
    state.broadcast(&status);
    Ok(Json(status))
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
    state.broadcast(&status);
    Ok(Json(status))
}

async fn pause(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.pause();
    state.broadcast(&status);
    Json(status)
}

async fn stop(State(state): State<AppState>) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.stop();
    state.broadcast(&status);
    Json(status)
}

async fn seek(
    State(state): State<AppState>,
    Json(payload): Json<SeekRequest>,
) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.seek(payload.seconds);
    state.broadcast(&status);
    Json(status)
}

async fn set_repeat(
    State(state): State<AppState>,
    Json(payload): Json<RepeatRequest>,
) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.set_repeat(payload.mode);
    state.broadcast(&status);
    Json(status)
}

async fn next_track(
    State(state): State<AppState>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.next().map_err(map_engine_err)?;
    state.broadcast(&status);
    Ok(Json(status))
}

async fn prev_track(
    State(state): State<AppState>,
) -> Result<Json<PlayerStatus>, (StatusCode, Json<ErrorResponse>)> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.prev().map_err(map_engine_err)?;
    state.broadcast(&status);
    Ok(Json(status))
}

async fn get_dsp(State(state): State<AppState>) -> Json<DspConfig> {
    let engine = state.engine.lock().expect("engine lock poisoned");
    Json(engine.dsp_config().clone())
}

async fn update_dsp(
    State(state): State<AppState>,
    Json(payload): Json<DspConfig>,
) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.set_dsp_config(payload);
    state.broadcast(&status);
    Json(status)
}

async fn set_volume(
    State(state): State<AppState>,
    Json(payload): Json<VolumeRequest>,
) -> Json<PlayerStatus> {
    let mut engine = state.engine.lock().expect("engine lock poisoned");
    let status = engine.set_volume(payload.volume);
    state.broadcast(&status);
    Json(status)
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(mut socket: WebSocket, state: AppState) {
    // Send initial status snapshot immediately on connect
    let initial = {
        let mut engine = state.engine.lock().expect("engine lock poisoned");
        engine.status()
    };
    if let Ok(json) = serde_json::to_string(&initial) {
        if socket.send(Message::Text(json.into())).await.is_err() {
            return;
        }
    }

    let mut rx = state.status_tx.subscribe();
    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Ok(status) => {
                        if let Ok(json) = serde_json::to_string(&status) {
                            if socket.send(Message::Text(json.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        if socket.send(Message::Pong(p)).await.is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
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
    let track_count = engine.library().len();
    let artwork = engine.artwork_store();
    let library_index = engine.library_index();
    info!("Discovered {} audio tracks", track_count);

    let (status_tx, _) = broadcast::channel::<PlayerStatus>(64);
    let state = AppState {
        engine: Arc::new(Mutex::new(engine)),
        artwork,
        library_index,
        status_tx,
    };

    {
        let eng = state.engine.lock().expect("engine lock poisoned");
        eng.start_artwork_prewarm(Some(state.prewarm_callback()));
    }

    // Background telemetry ticker: broadcasts live playback position & handles gapless/auto-advance
    let ticker_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        loop {
            interval.tick().await;
            let snapshot = {
                let mut eng = ticker_state.engine.lock().expect("engine lock poisoned");
                let st = eng.status();
                (st.state == PlaybackState::Playing).then_some(st)
            };
            if let Some(st) = snapshot {
                ticker_state.broadcast(&st);
            }
        }
    });

    let api = Router::new()
        .route("/health", get(health))
        .route("/status", get(get_status))
        .route("/ws", get(ws_handler))
        .route("/dsp", get(get_dsp).post(update_dsp))
        .route("/devices", get(list_devices))
        .route("/devices/select", post(select_device))
        .route("/library", get(get_library))
        .route("/library/rescan", post(rescan_library))
        .route("/browse", get(browse_library))
        .route("/albums", get(list_albums))
        .route("/artwork/{hash}", get(get_artwork))
        .route("/queue", get(get_queue))
        .route("/queue/enqueue", post(enqueue_track))
        .route("/queue/enqueue-folder", post(enqueue_folder))
        .route("/queue/clear", post(clear_queue))
        .route("/queue/jump", post(jump_queue))
        .route("/playback/play", post(play))
        .route("/playback/play-folder", post(play_folder))
        .route("/playback/pause", post(pause))
        .route("/playback/stop", post(stop))
        .route("/playback/seek", post(seek))
        .route("/playback/repeat", post(set_repeat))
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

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use tracing::{debug, warn};

use crate::game::GameError;
use crate::protocol::{ClientMessage, ServerMessage};
use crate::rooms::{RoomManager, RoomSession, normalize_room_code};

const INDEX_HTML: &str = include_str!("../web/index.html");
const WORDS_HTML: &str = include_str!("../web/words.html");
const STYLE_CSS: &str = include_str!("../web/style.css");
const APP_JS: &str = include_str!("../web/app.js");

const WS_PING_INTERVAL: Duration = Duration::from_secs(20);
const WS_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

pub struct AppState {
    pub rooms: RoomManager,
}

impl AppState {
    pub fn new(words: Vec<String>) -> Self {
        Self::with_dev_mode(words, false)
    }

    pub fn with_dev_mode(words: Vec<String>, dev_mode: bool) -> Self {
        Self {
            rooms: RoomManager::with_dev_mode(words, dev_mode),
        }
    }
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    rooms: usize,
    words: usize,
    dev_mode: bool,
}

#[derive(Debug, Serialize)]
struct WordsResponse<'a> {
    count: usize,
    words: &'a [String],
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(index_handler))
        .route("/room/{code}", get(index_handler))
        .route("/words", get(words_page_handler))
        .route("/ord", get(words_page_handler))
        .route("/static/style.css", get(style_handler))
        .route("/static/app.js", get(app_js_handler))
        .route("/api/health", get(health_handler))
        .route("/api/words", get(words_api_handler))
        .route("/ws", get(ws_upgrade_handler))
        .with_state(state)
}

fn serve_asset(
    dev_mode: bool,
    disk_path: &str,
    embedded: &'static str,
    content_type: &'static str,
) -> Response {
    if dev_mode {
        let body = std::fs::read_to_string(disk_path).unwrap_or_else(|_| embedded.to_owned());
        return (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, "no-store"),
            ],
            body,
        )
            .into_response();
    }

    ([(header::CONTENT_TYPE, content_type)], embedded).into_response()
}

async fn index_handler(State(state): State<Arc<AppState>>) -> Response {
    serve_asset(
        state.rooms.is_dev_mode(),
        "web/index.html",
        INDEX_HTML,
        "text/html; charset=utf-8",
    )
}

async fn words_page_handler(State(state): State<Arc<AppState>>) -> Response {
    serve_asset(
        state.rooms.is_dev_mode(),
        "web/words.html",
        WORDS_HTML,
        "text/html; charset=utf-8",
    )
}

async fn style_handler(State(state): State<Arc<AppState>>) -> Response {
    serve_asset(
        state.rooms.is_dev_mode(),
        "web/style.css",
        STYLE_CSS,
        "text/css; charset=utf-8",
    )
}

async fn app_js_handler(State(state): State<Arc<AppState>>) -> Response {
    serve_asset(
        state.rooms.is_dev_mode(),
        "web/app.js",
        APP_JS,
        "application/javascript; charset=utf-8",
    )
}

async fn health_handler(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        rooms: state.rooms.room_count().await,
        words: state.rooms.word_pool_size(),
        dev_mode: state.rooms.is_dev_mode(),
    })
}

async fn words_api_handler(State(state): State<Arc<AppState>>) -> Response {
    let words = state.rooms.words();
    Json(WordsResponse {
        count: words.len(),
        words,
    })
    .into_response()
}

async fn ws_upgrade_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn recv_session_msg(session: &mut Option<RoomSession>) -> Option<ServerMessage> {
    match session {
        Some(s) => s.rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn send_server_message(socket: &mut WebSocket, msg: &ServerMessage) -> Result<(), ()> {
    let payload = serde_json::to_string(msg).map_err(|err| {
        warn!(error = %err, "Failed to serialize ServerMessage");
    })?;
    socket
        .send(Message::Text(payload.into()))
        .await
        .map_err(|_| ())
}

async fn send_error(socket: &mut WebSocket, err: GameError) -> Result<(), ()> {
    send_server_message(
        socket,
        &ServerMessage::Error {
            code: err.code.to_owned(),
            message: err.message,
        },
    )
    .await
}

async fn handle_socket(mut socket: WebSocket, state: Arc<AppState>) {
    let mut session: Option<RoomSession> = None;
    let mut last_seen = Instant::now();
    let mut ping_interval = tokio::time::interval(WS_PING_INTERVAL);
    // First tick fires immediately; consume it so the first Ping goes out after WS_PING_INTERVAL.
    ping_interval.tick().await;

    loop {
        tokio::select! {
            maybe_out = recv_session_msg(&mut session) => {
                match maybe_out {
                    Some(server_msg) => {
                        if send_server_message(&mut socket, &server_msg).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        // Session sender was dropped (e.g., superseded by a reconnect on a new socket).
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
            maybe_in = socket.recv() => {
                match maybe_in {
                    Some(Ok(Message::Text(text))) => {
                        last_seen = Instant::now();
                        match serde_json::from_str::<ClientMessage>(text.as_str()) {
                            Ok(client_msg) => {
                                if handle_client_message(&state, &mut session, &mut socket, client_msg).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                debug!(error = %err, "Invalid client JSON");
                                if send_error(
                                    &mut socket,
                                    GameError::new("invalid_message", "Ogiltigt meddelandeformat."),
                                ).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Pong(_))) | Some(Ok(Message::Ping(_))) => {
                        last_seen = Instant::now();
                    }
                    Some(Ok(Message::Binary(_))) => {
                        last_seen = Instant::now();
                        if send_error(
                            &mut socket,
                            GameError::new("invalid_message", "Binära meddelanden stöds inte."),
                        ).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        break;
                    }
                    Some(Err(err)) => {
                        debug!(error = %err, "WebSocket receive error");
                        break;
                    }
                }
            }
            _ = ping_interval.tick() => {
                if last_seen.elapsed() >= WS_IDLE_TIMEOUT {
                    debug!("Closing idle WebSocket connection");
                    let _ = socket.send(Message::Close(None)).await;
                    break;
                }
                if socket.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
        }
    }

    if let Some(s) = session.take() {
        state
            .rooms
            .disconnect(&s.room_code, &s.player_id, s.conn_id)
            .await;
    }
}

async fn handle_client_message(
    state: &Arc<AppState>,
    session: &mut Option<RoomSession>,
    socket: &mut WebSocket,
    msg: ClientMessage,
) -> Result<(), ()> {
    match msg {
        ClientMessage::Ping => {
            send_server_message(socket, &ServerMessage::Pong).await?;
        }
        ClientMessage::CreateRoom {
            name,
            team_count,
            options,
        } => {
            if let Some(prev) = session.take() {
                state
                    .rooms
                    .leave_room(&prev.room_code, &prev.player_id, prev.conn_id)
                    .await;
            }
            match state
                .rooms
                .create_room_with_options(&name, team_count, options)
                .await
            {
                Ok(new_session) => *session = Some(new_session),
                Err(err) => send_error(socket, err).await?,
            }
        }
        ClientMessage::JoinRoom {
            room_code,
            name,
            player_token,
        } => {
            let normalized = normalize_room_code(&room_code);
            if let Some(prev) = session.take() {
                if prev.room_code == normalized {
                    state
                        .rooms
                        .disconnect(&prev.room_code, &prev.player_id, prev.conn_id)
                        .await;
                } else {
                    state
                        .rooms
                        .leave_room(&prev.room_code, &prev.player_id, prev.conn_id)
                        .await;
                }
            }
            match state
                .rooms
                .join_room(&normalized, &name, player_token.as_deref())
                .await
            {
                Ok(new_session) => *session = Some(new_session),
                Err(err) => send_error(socket, err).await?,
            }
        }
        ClientMessage::LeaveRoom => {
            if let Some(prev) = session.take() {
                state
                    .rooms
                    .leave_room(&prev.room_code, &prev.player_id, prev.conn_id)
                    .await;
            }
            send_server_message(socket, &ServerMessage::LeftRoom).await?;
        }
        ClientMessage::SetTeamCount { team_count } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .set_team_count(&s.room_code, &s.player_id, team_count)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::SetRoomOptions { options } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .set_room_options(&s.room_code, &s.player_id, options)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::SetAssignment { team, role } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .set_assignment(&s.room_code, &s.player_id, team, role)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::StartGame => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state.rooms.start_game(&s.room_code, &s.player_id).await {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::SubmitClue { word, count, turn } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .submit_clue(&s.room_code, &s.player_id, word, count, turn)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::ReviewClue { approve, turn } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .review_clue(&s.room_code, &s.player_id, approve, turn)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::RevealCard { index, turn } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .reveal_card(&s.room_code, &s.player_id, index, turn)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::EndTurn { turn } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .end_turn(&s.room_code, &s.player_id, turn)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::ForceEndTurn => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state.rooms.force_end_turn(&s.room_code, &s.player_id).await {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::KickPlayer { player_id } => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .kick_player(&s.room_code, &s.player_id, &player_id)
                .await
            {
                send_error(socket, err).await?;
            }
        }
        ClientMessage::ReturnToLobby => {
            let Some(s) = session.as_ref() else {
                return send_error(socket, not_in_room_error()).await;
            };
            if let Err(err) = state
                .rooms
                .return_to_lobby(&s.room_code, &s.player_id)
                .await
            {
                send_error(socket, err).await?;
            }
        }
    }
    Ok(())
}

fn not_in_room_error() -> GameError {
    GameError::new("not_in_room", "Du är inte ansluten till något rum.")
}

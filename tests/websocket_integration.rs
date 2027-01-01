use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tower::ServiceExt;

use ordspel::protocol::{
    CardColor, ClientMessage, Phase, Role, RoomOptions, RoomSnapshot, ServerMessage, Team,
    TurnPhase, WinReason,
};
use ordspel::words::load_default_words;
use ordspel::{AppState, build_router};

type WsClient = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn spawn_server() -> (SocketAddr, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let words = load_default_words().expect("load default words");
    let state = Arc::new(AppState::new(words));
    let app = build_router(Arc::clone(&state));

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");

    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    (addr, state, handle)
}

async fn connect_ws(addr: SocketAddr) -> WsClient {
    let url = format!("ws://{addr}/ws");
    let (stream, _) = connect_async(&url).await.expect("connect ws");
    stream
}

async fn send_msg(ws: &mut WsClient, msg: &ClientMessage) {
    let json = serde_json::to_string(msg).expect("serialize client message");
    ws.send(WsMessage::Text(json.into()))
        .await
        .expect("send ws message");
}

async fn recv_msg(ws: &mut WsClient) -> ServerMessage {
    let deadline = Duration::from_secs(5);
    timeout(deadline, async {
        while let Some(frame) = ws.next().await {
            match frame.expect("ws frame") {
                WsMessage::Text(txt) => {
                    return serde_json::from_str::<ServerMessage>(txt.as_str())
                        .expect("parse server message");
                }
                WsMessage::Ping(_) | WsMessage::Pong(_) => continue,
                other => panic!("unexpected ws frame: {other:?}"),
            }
        }
        panic!("ws stream ended unexpectedly");
    })
    .await
    .expect("timed out waiting for server message")
}

async fn recv_state_until<F>(ws: &mut WsClient, mut predicate: F) -> RoomSnapshot
where
    F: FnMut(&RoomSnapshot) -> bool,
{
    let deadline = Duration::from_secs(5);
    timeout(deadline, async {
        loop {
            match recv_msg(ws).await {
                ServerMessage::RoomState(snap) if predicate(&snap) => return snap,
                ServerMessage::RoomState(_) => continue,
                other => panic!("expected RoomState, got {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for matching RoomState")
}

#[tokio::test]
async fn http_routes_and_health_endpoint_work() {
    let words = load_default_words().expect("load default words");
    let expected_word_count = words.len();
    let state = Arc::new(AppState::new(words));
    let app = build_router(Arc::clone(&state));

    // Create one room to verify health reflects live room count
    let _session = state.rooms.create_room("HealthCheck", 2).await.unwrap();

    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let body_bytes = health_resp.into_body().collect().await.unwrap().to_bytes();
    let health_json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(health_json["status"], "ok");
    assert_eq!(health_json["rooms"], 1);
    assert_eq!(health_json["words"], expected_word_count);

    let words_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/words")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(words_resp.status(), StatusCode::OK);
    let words_bytes = words_resp.into_body().collect().await.unwrap().to_bytes();
    let words_json: serde_json::Value = serde_json::from_slice(&words_bytes).unwrap();
    assert_eq!(words_json["count"], expected_word_count);
    assert_eq!(
        words_json["words"].as_array().unwrap().len(),
        expected_word_count
    );

    for (uri, expected_ct) in [
        ("/", "text/html"),
        ("/room/ABCD", "text/html"),
        ("/words", "text/html"),
        ("/ord", "text/html"),
        ("/static/style.css", "text/css"),
        ("/static/app.js", "application/javascript"),
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "failed on {uri}");
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(ct.contains(expected_ct), "unexpected content-type on {uri}: {ct}");
    }
}

#[tokio::test]
async fn two_team_websocket_gameplay_and_unauthorized_click_rejection() {
    let (addr, _state, server_handle) = spawn_server().await;

    let mut host_ws = connect_ws(addr).await;
    let mut blue_op_ws = connect_ws(addr).await;
    let mut red_op_ws = connect_ws(addr).await;

    // Invalid JSON returns Error without closing the socket
    host_ws
        .send(WsMessage::Text("{not valid json".into()))
        .await
        .unwrap();
    match recv_msg(&mut host_ws).await {
        ServerMessage::Error { code, .. } => assert_eq!(code, "invalid_message"),
        other => panic!("expected invalid_message Error, got {other:?}"),
    }

    // Host creates 2-team room
    send_msg(
        &mut host_ws,
        &ClientMessage::CreateRoom {
            name: "Lagledare".into(),
            team_count: 2,
            options: RoomOptions::default(),
        },
    )
    .await;
    let room_code = match recv_msg(&mut host_ws).await {
        ServerMessage::Session { room_code, .. } => room_code,
        other => panic!("expected Session, got {other:?}"),
    };
    let _ = recv_msg(&mut host_ws).await;

    // Blue Operative and Red Operative join
    send_msg(
        &mut blue_op_ws,
        &ClientMessage::JoinRoom {
            room_code: room_code.clone(),
            name: "BlåSpelare".into(),
            player_token: None,
        },
    )
    .await;
    let _ = recv_msg(&mut blue_op_ws).await; // Session

    send_msg(
        &mut red_op_ws,
        &ClientMessage::JoinRoom {
            room_code: room_code.clone(),
            name: "RödSpelare".into(),
            player_token: None,
        },
    )
    .await;
    let _ = recv_msg(&mut red_op_ws).await; // Session

    // Assign roles: Host = Blue Spymaster, blue_op = Blue Operative, red_op = Red Operative
    send_msg(
        &mut host_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Blue),
            role: Role::Spymaster,
        },
    )
    .await;
    send_msg(
        &mut blue_op_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Blue),
            role: Role::Operative,
        },
    )
    .await;
    send_msg(
        &mut red_op_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Red),
            role: Role::Operative,
        },
    )
    .await;

    // Wait until host sees both operatives assigned before starting
    let _ = recv_state_until(&mut host_ws, |s| {
        s.players
            .iter()
            .any(|p| p.team == Some(Team::Blue) && p.role == Role::Operative)
            && s.players
                .iter()
                .any(|p| p.team == Some(Team::Red) && p.role == Role::Operative)
    })
    .await;

    send_msg(&mut host_ws, &ClientMessage::StartGame).await;

    let spy_state = recv_state_until(&mut host_ws, |s| s.phase == Phase::Playing).await;
    let blue_state = recv_state_until(&mut blue_op_ws, |s| s.phase == Phase::Playing).await;
    let red_state = recv_state_until(&mut red_op_ws, |s| s.phase == Phase::Playing).await;

    // Spymaster sees all colors, Operatives see NONE
    assert!(spy_state.board.iter().all(|c| c.color.is_some()));
    assert!(blue_state.board.iter().all(|c| c.color.is_none()));
    assert!(red_state.board.iter().all(|c| c.color.is_none()));
    assert!(blue_state.can_click);
    assert!(!spy_state.can_click);
    assert!(!red_state.can_click);

    let blue_card_idx = spy_state
        .board
        .iter()
        .find(|c| c.color == Some(CardColor::Blue))
        .unwrap()
        .index;
    let black_card_idx = spy_state
        .board
        .iter()
        .find(|c| c.color == Some(CardColor::Black))
        .unwrap()
        .index;
    let turn = spy_state.turn;

    // 1. Spymaster click rejected
    send_msg(
        &mut host_ws,
        &ClientMessage::RevealCard {
            index: blue_card_idx,
            turn,
        },
    )
    .await;
    match recv_msg(&mut host_ws).await {
        ServerMessage::Error { code, .. } => assert_eq!(code, "spymaster_cannot_click"),
        other => panic!("expected spymaster_cannot_click, got {other:?}"),
    }

    // 2. Off-turn Red Operative click rejected
    send_msg(
        &mut red_op_ws,
        &ClientMessage::RevealCard {
            index: blue_card_idx,
            turn,
        },
    )
    .await;
    match recv_msg(&mut red_op_ws).await {
        ServerMessage::Error { code, .. } => assert_eq!(code, "not_your_turn"),
        other => panic!("expected not_your_turn, got {other:?}"),
    }

    // 3. Stale turn click rejected
    send_msg(
        &mut blue_op_ws,
        &ClientMessage::RevealCard {
            index: blue_card_idx,
            turn: turn + 5,
        },
    )
    .await;
    match recv_msg(&mut blue_op_ws).await {
        ServerMessage::Error { code, .. } => assert_eq!(code, "stale_turn"),
        other => panic!("expected stale_turn, got {other:?}"),
    }

    // 4. Authorized Blue Operative clicks Blue card -> keeps turn
    send_msg(
        &mut blue_op_ws,
        &ClientMessage::RevealCard {
            index: blue_card_idx,
            turn,
        },
    )
    .await;
    let after_blue =
        recv_state_until(&mut blue_op_ws, |s| s.board[blue_card_idx].revealed).await;
    assert_eq!(after_blue.active_team, Some(Team::Blue));
    assert_eq!(after_blue.board[blue_card_idx].color, Some(CardColor::Blue));
    assert_eq!(after_blue.remaining.blue, 8);

    // 5. Blue Operative clicks Black card -> Red wins immediately, all colors revealed
    send_msg(
        &mut blue_op_ws,
        &ClientMessage::RevealCard {
            index: black_card_idx,
            turn: after_blue.turn,
        },
    )
    .await;
    let finished = recv_state_until(&mut blue_op_ws, |s| s.phase == Phase::Finished).await;
    assert_eq!(finished.winner, Some(Team::Red));
    assert_eq!(finished.win_reason, Some(WinReason::OpponentsEliminated));
    assert!(finished.board.iter().all(|c| c.color.is_some()));

    server_handle.abort();
}

#[tokio::test]
async fn reconnect_via_token_preserves_state_even_when_old_socket_closes_later() {
    let (addr, _state, server_handle) = spawn_server().await;

    let mut ws1 = connect_ws(addr).await;
    send_msg(
        &mut ws1,
        &ClientMessage::CreateRoom {
            name: "Återanslutare".into(),
            team_count: 2,
            options: RoomOptions::default(),
        },
    )
    .await;
    let (room_code, player_id, token) = match recv_msg(&mut ws1).await {
        ServerMessage::Session {
            room_code,
            player_id,
            player_token,
        } => (room_code, player_id, player_token),
        other => panic!("expected Session, got {other:?}"),
    };
    let _ = recv_msg(&mut ws1).await;

    send_msg(
        &mut ws1,
        &ClientMessage::SetAssignment {
            team: Some(Team::Blue),
            role: Role::Spymaster,
        },
    )
    .await;
    let _ = recv_state_until(&mut ws1, |s| {
        s.players[0].team == Some(Team::Blue) && s.players[0].role == Role::Spymaster
    })
    .await;

    // Second socket reconnects with token BEFORE ws1 closes
    let mut ws2 = connect_ws(addr).await;
    send_msg(
        &mut ws2,
        &ClientMessage::JoinRoom {
            room_code: room_code.clone(),
            name: "".into(),
            player_token: Some(token.clone()),
        },
    )
    .await;

    match recv_msg(&mut ws2).await {
        ServerMessage::Session {
            player_id: reconnected_id,
            player_token: reconnected_token,
            ..
        } => {
            assert_eq!(reconnected_id, player_id);
            assert_eq!(reconnected_token, token);
        }
        other => panic!("expected Session on reconnect, got {other:?}"),
    }
    let state2 = recv_state_until(&mut ws2, |s| s.players.len() == 1).await;
    assert!(state2.players[0].connected);
    assert!(state2.players[0].is_host);
    assert_eq!(state2.players[0].team, Some(Team::Blue));
    assert_eq!(state2.players[0].role, Role::Spymaster);

    // Close ws1 now; ws2 should still stay connected and Ping -> Pong should succeed
    drop(ws1);
    tokio::time::sleep(Duration::from_millis(50)).await;

    send_msg(&mut ws2, &ClientMessage::Ping).await;
    match recv_msg(&mut ws2).await {
        ServerMessage::Pong => {}
        other => panic!("expected Pong after old socket closed, got {other:?}"),
    }

    server_handle.abort();
}

#[tokio::test]
async fn three_team_websocket_gameplay_elimination_and_win() {
    let (addr, _state, server_handle) = spawn_server().await;

    let mut blue_ws = connect_ws(addr).await;
    let mut red_ws = connect_ws(addr).await;
    let mut green_ws = connect_ws(addr).await;
    let mut spy_ws = connect_ws(addr).await;

    send_msg(
        &mut blue_ws,
        &ClientMessage::CreateRoom {
            name: "Blå".into(),
            team_count: 3,
            options: RoomOptions::default(),
        },
    )
    .await;
    let room_code = match recv_msg(&mut blue_ws).await {
        ServerMessage::Session { room_code, .. } => room_code,
        other => panic!("expected Session, got {other:?}"),
    };
    let _ = recv_msg(&mut blue_ws).await;

    for (ws, name) in [
        (&mut red_ws, "Röd"),
        (&mut green_ws, "Grön"),
        (&mut spy_ws, "Lagledare"),
    ] {
        send_msg(
            ws,
            &ClientMessage::JoinRoom {
                room_code: room_code.clone(),
                name: name.into(),
                player_token: None,
            },
        )
        .await;
        let _ = recv_msg(ws).await; // Session
    }

    send_msg(
        &mut blue_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Blue),
            role: Role::Operative,
        },
    )
    .await;
    send_msg(
        &mut red_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Red),
            role: Role::Operative,
        },
    )
    .await;
    send_msg(
        &mut green_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Green),
            role: Role::Operative,
        },
    )
    .await;
    send_msg(
        &mut spy_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Red),
            role: Role::Spymaster,
        },
    )
    .await;

    let _ = recv_state_until(&mut blue_ws, |s| {
        s.players
            .iter()
            .any(|p| p.team == Some(Team::Blue) && p.role == Role::Operative)
            && s.players
                .iter()
                .any(|p| p.team == Some(Team::Red) && p.role == Role::Operative)
            && s.players
                .iter()
                .any(|p| p.team == Some(Team::Green) && p.role == Role::Operative)
            && s.players
                .iter()
                .any(|p| p.team == Some(Team::Red) && p.role == Role::Spymaster)
    })
    .await;

    send_msg(&mut blue_ws, &ClientMessage::StartGame).await;
    let spy_state = recv_state_until(&mut spy_ws, |s| s.phase == Phase::Playing).await;
    assert_eq!(spy_state.remaining.blue, 9);
    assert_eq!(spy_state.remaining.red, 8);
    assert_eq!(spy_state.remaining.green, Some(7));

    let black_idx = spy_state
        .board
        .iter()
        .find(|c| c.color == Some(CardColor::Black))
        .unwrap()
        .index;

    // Blue hits Black -> Blue eliminated, Red gets turn
    send_msg(
        &mut blue_ws,
        &ClientMessage::RevealCard {
            index: black_idx,
            turn: spy_state.turn,
        },
    )
    .await;
    let after_black = recv_state_until(&mut spy_ws, |s| !s.eliminated_teams.is_empty()).await;
    assert_eq!(after_black.phase, Phase::Playing);
    assert_eq!(after_black.eliminated_teams, vec![Team::Blue]);
    assert_eq!(after_black.active_team, Some(Team::Red));

    // Red reveals all 8 Red cards in a row to win
    let red_indices: Vec<usize> = spy_state
        .board
        .iter()
        .filter(|c| c.color == Some(CardColor::Red))
        .map(|c| c.index)
        .collect();
    assert_eq!(red_indices.len(), 8);

    let turn = after_black.turn;
    for idx in red_indices {
        send_msg(&mut red_ws, &ClientMessage::RevealCard { index: idx, turn }).await;
    }

    let won_state = recv_state_until(&mut red_ws, |s| s.phase == Phase::Finished).await;
    assert_eq!(won_state.winner, Some(Team::Red));
    assert_eq!(won_state.win_reason, Some(WinReason::AllWordsFound));

    server_handle.abort();
}

#[tokio::test]
async fn websocket_room_options_clue_approval_guess_limit_and_turn_timer() {
    let (addr, _state, server_handle) = spawn_server().await;

    let mut blue_spy_ws = connect_ws(addr).await;
    let mut blue_op_ws = connect_ws(addr).await;
    let mut red_spy_ws = connect_ws(addr).await;
    let mut red_op_ws = connect_ws(addr).await;

    let options = RoomOptions {
        written_clues: true,
        clue_approval: true,
        clue_count_in_app: true,
        limit_guesses: true,
        turn_timer_enabled: true,
        turn_timer_secs: 1,
    };

    send_msg(
        &mut blue_spy_ws,
        &ClientMessage::CreateRoom {
            name: "BlueSpy".into(),
            team_count: 2,
            options,
        },
    )
    .await;
    let room_code = match recv_msg(&mut blue_spy_ws).await {
        ServerMessage::Session { room_code, .. } => room_code,
        other => panic!("expected Session, got {other:?}"),
    };
    let initial = recv_state_until(&mut blue_spy_ws, |s| s.options == options).await;
    assert!(initial.options.written_clues);
    assert!(initial.options.clue_approval);
    assert!(initial.options.clue_count_in_app);
    assert!(initial.options.limit_guesses);
    assert!(initial.options.turn_timer_enabled);
    assert_eq!(initial.options.turn_timer_secs, 1);

    for (ws, name) in [
        (&mut blue_op_ws, "BlueOp"),
        (&mut red_spy_ws, "RedSpy"),
        (&mut red_op_ws, "RedOp"),
    ] {
        send_msg(
            ws,
            &ClientMessage::JoinRoom {
                room_code: room_code.clone(),
                name: name.into(),
                player_token: None,
            },
        )
        .await;
        let _ = recv_msg(ws).await; // Session
    }

    send_msg(
        &mut blue_spy_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Blue),
            role: Role::Spymaster,
        },
    )
    .await;
    send_msg(
        &mut blue_op_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Blue),
            role: Role::Operative,
        },
    )
    .await;
    send_msg(
        &mut red_spy_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Red),
            role: Role::Spymaster,
        },
    )
    .await;
    send_msg(
        &mut red_op_ws,
        &ClientMessage::SetAssignment {
            team: Some(Team::Red),
            role: Role::Operative,
        },
    )
    .await;

    let _ = recv_state_until(&mut blue_spy_ws, |s| {
        s.players.len() == 4 && s.players.iter().all(|p| p.team.is_some())
    })
    .await;

    send_msg(&mut blue_spy_ws, &ClientMessage::StartGame).await;
    let blue_start = recv_state_until(&mut blue_spy_ws, |s| s.phase == Phase::Playing).await;
    assert_eq!(blue_start.active_team, Some(Team::Blue));
    assert_eq!(blue_start.turn_phase, TurnPhase::WaitingForClue);
    assert!(blue_start.turn_remaining_ms.is_some());

    // Wait for the 1-second timer to expire and automatically advance Blue -> Red!
    let after_timeout =
        recv_state_until(&mut red_spy_ws, |s| s.active_team == Some(Team::Red)).await;
    assert_eq!(after_timeout.turn, 2);
    assert_eq!(after_timeout.turn_phase, TurnPhase::WaitingForClue);

    // Red Spymaster submits clue immediately -> enters PendingApproval (timer pauses)
    send_msg(
        &mut red_spy_ws,
        &ClientMessage::SubmitClue {
            word: Some("Vinter".into()),
            count: Some(1),
            turn: after_timeout.turn,
        },
    )
    .await;
    let pending_blue = recv_state_until(&mut blue_spy_ws, |s| {
        s.turn == 2 && s.turn_phase == TurnPhase::PendingApproval
    })
    .await;
    assert!(pending_blue.can_approve_clue);
    assert!(pending_blue.turn_timer_paused);

    // Blue Spymaster approves -> Red enters Guessing
    send_msg(
        &mut blue_spy_ws,
        &ClientMessage::ReviewClue {
            approve: true,
            turn: 2,
        },
    )
    .await;
    let red_guessing = recv_state_until(&mut red_op_ws, |s| {
        s.turn == 2 && s.turn_phase == TurnPhase::Guessing
    })
    .await;
    assert!(red_guessing.can_click);
    assert_eq!(
        red_guessing.clue.as_ref().and_then(|c| c.word.as_deref()),
        Some("Vinter")
    );
    assert_eq!(red_guessing.clue.as_ref().and_then(|c| c.count), Some(1));

    // Red Operative guesses 1 Red card -> hits guess limit (1) -> automatically advances to Blue!
    let red_card_idx = pending_blue
        .board
        .iter()
        .find(|c| c.color == Some(CardColor::Red))
        .unwrap()
        .index;
    send_msg(
        &mut red_op_ws,
        &ClientMessage::RevealCard {
            index: red_card_idx,
            turn: 2,
        },
    )
    .await;
    let after_limit = recv_state_until(&mut blue_spy_ws, |s| {
        s.turn == 3 && s.active_team == Some(Team::Blue)
    })
    .await;
    assert_eq!(after_limit.turn_phase, TurnPhase::WaitingForClue);

    server_handle.abort();
}

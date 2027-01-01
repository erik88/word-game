use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rand::Rng;
use tokio::sync::{Mutex, RwLock, mpsc};
use tokio::task::JoinHandle;
use tracing::info;

use crate::game::{GameError, Room};
use crate::protocol::{Phase, Role, RoomOptions, ServerMessage, Team};

const ROOM_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const ROOM_CODE_LEN: usize = 4;

#[derive(Debug)]
pub struct RoomSession {
    pub room_code: String,
    pub player_id: String,
    pub conn_id: u64,
    pub rx: mpsc::UnboundedReceiver<ServerMessage>,
}

struct ConnectionHandle {
    conn_id: u64,
    tx: mpsc::UnboundedSender<ServerMessage>,
}

struct RoomEntry {
    room: Room,
    connections: HashMap<String, ConnectionHandle>,
    timer_handle: Option<JoinHandle<()>>,
    timer_deadline: Option<Instant>,
}

impl Drop for RoomEntry {
    fn drop(&mut self) {
        if let Some(handle) = self.timer_handle.take() {
            handle.abort();
        }
    }
}

impl RoomEntry {
    fn broadcast_state(&self) {
        for (player_id, handle) in &self.connections {
            let snapshot = self.room.snapshot_for(player_id);
            let _ = handle.tx.send(ServerMessage::RoomState(snapshot));
        }
    }

    fn sync_turn_timer(&mut self, entry_arc: &Arc<Mutex<RoomEntry>>) {
        let desired = if self.room.phase == Phase::Playing && self.room.options.turn_timer_enabled {
            self.room.turn_deadline
        } else {
            None
        };

        if desired == self.timer_deadline {
            return;
        }

        if let Some(handle) = self.timer_handle.take() {
            handle.abort();
        }
        self.timer_deadline = desired;

        if let Some(deadline) = desired {
            let expected_round = self.room.round;
            let expected_turn = self.room.turn;
            let wait = deadline.saturating_duration_since(Instant::now());
            let weak_entry = Arc::downgrade(entry_arc);

            let handle = tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                if let Some(entry_arc) = weak_entry.upgrade() {
                    let mut entry = entry_arc.lock().await;
                    if entry.room.expire_turn_if_due(expected_round, expected_turn) {
                        entry.sync_turn_timer(&entry_arc);
                        entry.broadcast_state();
                    }
                }
            });
            self.timer_handle = Some(handle);
        }
    }
}

pub struct RoomManager {
    words: Arc<Vec<String>>,
    rooms: RwLock<HashMap<String, Arc<Mutex<RoomEntry>>>>,
    next_conn_id: AtomicU64,
    dev_mode: bool,
}

impl RoomManager {
    pub fn new(words: Vec<String>) -> Self {
        Self::with_dev_mode(words, false)
    }

    pub fn with_dev_mode(words: Vec<String>, dev_mode: bool) -> Self {
        Self {
            words: Arc::new(words),
            rooms: RwLock::new(HashMap::new()),
            next_conn_id: AtomicU64::new(1),
            dev_mode,
        }
    }

    pub fn is_dev_mode(&self) -> bool {
        self.dev_mode
    }

    pub fn word_pool_size(&self) -> usize {
        self.words.len()
    }

    pub fn words(&self) -> &[String] {
        &self.words
    }

    pub async fn room_count(&self) -> usize {
        self.rooms.read().await.len()
    }

    pub async fn create_room(
        &self,
        host_name: &str,
        team_count: u8,
    ) -> Result<RoomSession, GameError> {
        self.create_room_with_options(host_name, team_count, RoomOptions::default())
            .await
    }

    pub async fn create_room_with_options(
        &self,
        host_name: &str,
        team_count: u8,
        options: RoomOptions,
    ) -> Result<RoomSession, GameError> {
        let mut rooms = self.rooms.write().await;
        let code = generate_unique_room_code(&rooms);
        let (room, outcome) = Room::new_with_options(
            code.clone(),
            host_name,
            team_count,
            options,
            Arc::clone(&self.words),
        )?;
        let room = room.with_dev_mode(self.dev_mode);

        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();

        let _ = tx.send(ServerMessage::Session {
            room_code: code.clone(),
            player_id: outcome.player_id.clone(),
            player_token: outcome.player_token.clone(),
        });

        let mut connections = HashMap::new();
        connections.insert(outcome.player_id.clone(), ConnectionHandle { conn_id, tx });

        let entry = RoomEntry {
            room,
            connections,
            timer_handle: None,
            timer_deadline: None,
        };
        entry.broadcast_state();

        rooms.insert(code.clone(), Arc::new(Mutex::new(entry)));
        info!(room_code = %code, player_id = %outcome.player_id, team_count, "Created room");

        Ok(RoomSession {
            room_code: code,
            player_id: outcome.player_id,
            conn_id,
            rx,
        })
    }

    pub async fn join_room(
        &self,
        room_code: &str,
        name: &str,
        player_token: Option<&str>,
    ) -> Result<RoomSession, GameError> {
        let normalized_code = normalize_room_code(room_code);
        let entry_arc = self.get_room_entry(&normalized_code).await?;

        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();

        let mut entry = entry_arc.lock().await;
        let outcome = entry.room.join_or_reconnect(name, player_token);

        let _ = tx.send(ServerMessage::Session {
            room_code: normalized_code.clone(),
            player_id: outcome.player_id.clone(),
            player_token: outcome.player_token.clone(),
        });

        // Replacing an existing connection handle drops the old sender, cleanly closing the stale socket.
        entry
            .connections
            .insert(outcome.player_id.clone(), ConnectionHandle { conn_id, tx });
        entry.broadcast_state();

        info!(
            room_code = %normalized_code,
            player_id = %outcome.player_id,
            reconnected = outcome.reconnected,
            "Player joined room"
        );

        Ok(RoomSession {
            room_code: normalized_code,
            player_id: outcome.player_id,
            conn_id,
            rx,
        })
    }

    pub async fn set_team_count(
        &self,
        room_code: &str,
        player_id: &str,
        team_count: u8,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.set_team_count(player_id, team_count))
            .await
    }

    pub async fn set_room_options(
        &self,
        room_code: &str,
        player_id: &str,
        options: RoomOptions,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| {
            room.set_room_options(player_id, options)
        })
        .await
    }

    pub async fn set_assignment(
        &self,
        room_code: &str,
        player_id: &str,
        team: Option<Team>,
        role: Role,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.set_assignment(player_id, team, role))
            .await
    }

    pub async fn start_game(&self, room_code: &str, player_id: &str) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.start_game(player_id))
            .await
    }

    pub async fn submit_clue(
        &self,
        room_code: &str,
        player_id: &str,
        word: Option<String>,
        count: Option<u8>,
        turn: u32,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| {
            room.submit_clue(player_id, word, count, turn)
        })
        .await
    }

    pub async fn review_clue(
        &self,
        room_code: &str,
        player_id: &str,
        approve: bool,
        turn: u32,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| {
            room.review_clue(player_id, approve, turn)
        })
        .await
    }

    pub async fn reveal_card(
        &self,
        room_code: &str,
        player_id: &str,
        index: usize,
        turn: u32,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.reveal_card(player_id, index, turn))
            .await
    }

    pub async fn end_turn(
        &self,
        room_code: &str,
        player_id: &str,
        turn: u32,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.end_turn(player_id, turn))
            .await
    }

    pub async fn force_end_turn(&self, room_code: &str, player_id: &str) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.force_end_turn(player_id))
            .await
    }

    pub async fn kick_player(
        &self,
        room_code: &str,
        host_id: &str,
        target_id: &str,
    ) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.kick_player(host_id, target_id))
            .await
    }

    pub async fn return_to_lobby(&self, room_code: &str, player_id: &str) -> Result<(), GameError> {
        self.mutate_and_broadcast(room_code, |room| room.return_to_lobby(player_id))
            .await
    }

    /// Handles an explicit `LeaveRoom` action, removing the player and transferring host if needed.
    pub async fn leave_room(&self, room_code: &str, player_id: &str, conn_id: u64) {
        let Ok(entry_arc) = self.get_room_entry(room_code).await else {
            return;
        };

        let mut entry = entry_arc.lock().await;
        let is_current = entry
            .connections
            .get(player_id)
            .is_some_and(|h| h.conn_id == conn_id);

        if is_current {
            entry.connections.remove(player_id);
        }
        if entry.room.leave_player(player_id) {
            entry.broadcast_state();
        }
    }

    /// Handles a socket disconnect. Ignores stale disconnects whose `conn_id` has been superseded.
    pub async fn disconnect(&self, room_code: &str, player_id: &str, conn_id: u64) {
        let Ok(entry_arc) = self.get_room_entry(room_code).await else {
            return;
        };

        let mut entry = entry_arc.lock().await;
        let is_current = entry
            .connections
            .get(player_id)
            .is_some_and(|h| h.conn_id == conn_id);

        if !is_current {
            return;
        }

        entry.connections.remove(player_id);
        if entry.room.disconnect_player(player_id) {
            entry.broadcast_state();
        }
    }

    /// Removes rooms that have been empty for at least `empty_ttl` or inactive for at least `inactive_ttl`.
    pub async fn cleanup_expired(&self, empty_ttl: Duration, inactive_ttl: Duration) -> usize {
        let mut rooms = self.rooms.write().await;
        let mut expired_codes = Vec::new();

        for (code, entry_arc) in rooms.iter() {
            let entry = entry_arc.lock().await;
            if entry.room.is_expired(empty_ttl, inactive_ttl) {
                expired_codes.push(code.clone());
            }
        }

        for code in &expired_codes {
            rooms.remove(code);
            info!(room_code = %code, "Removed expired room");
        }

        expired_codes.len()
    }

    async fn mutate_and_broadcast<F>(&self, room_code: &str, action: F) -> Result<(), GameError>
    where
        F: FnOnce(&mut Room) -> Result<(), GameError>,
    {
        let entry_arc = self.get_room_entry(room_code).await?;
        let mut entry = entry_arc.lock().await;
        action(&mut entry.room)?;
        entry.sync_turn_timer(&entry_arc);
        entry.broadcast_state();
        Ok(())
    }

    async fn get_room_entry(&self, room_code: &str) -> Result<Arc<Mutex<RoomEntry>>, GameError> {
        let normalized = normalize_room_code(room_code);
        self.rooms
            .read()
            .await
            .get(&normalized)
            .cloned()
            .ok_or_else(|| {
                GameError::new(
                    "room_not_found",
                    format!("Rummet \"{normalized}\" hittades inte."),
                )
            })
    }
}

pub fn normalize_room_code(code: &str) -> String {
    code.trim().to_uppercase()
}

fn generate_unique_room_code(existing: &HashMap<String, Arc<Mutex<RoomEntry>>>) -> String {
    let mut rng = rand::thread_rng();
    loop {
        let code: String = (0..ROOM_CODE_LEN)
            .map(|_| {
                let idx = rng.gen_range(0..ROOM_CODE_ALPHABET.len());
                ROOM_CODE_ALPHABET[idx] as char
            })
            .collect();
        if !existing.contains_key(&code) {
            return code;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::load_default_words;

    fn manager() -> RoomManager {
        RoomManager::new(load_default_words().expect("default words"))
    }

    #[tokio::test]
    async fn room_codes_use_unambiguous_4_letter_alphabet() {
        let mgr = manager();
        for _ in 0..30 {
            let session = mgr.create_room("Spelare", 2).await.unwrap();
            assert_eq!(session.room_code.len(), 4);
            assert!(
                session
                    .room_code
                    .chars()
                    .all(|c| c.is_ascii_uppercase() && c != 'I' && c != 'O')
            );
        }
    }

    #[tokio::test]
    async fn stale_disconnect_after_reconnect_does_not_mark_player_offline() {
        let mgr = manager();
        let mut session1 = mgr.create_room("Alice", 2).await.unwrap();

        let token = match session1.rx.recv().await.unwrap() {
            ServerMessage::Session { player_token, .. } => player_token,
            other => panic!("expected Session, got {other:?}"),
        };
        let _initial_state = session1.rx.recv().await.unwrap();

        // Reconnect on a second connection BEFORE the first disconnects
        let mut session2 = mgr
            .join_room(&session1.room_code, "Alice", Some(&token))
            .await
            .unwrap();
        assert_eq!(session2.player_id, session1.player_id);
        assert_ne!(session2.conn_id, session1.conn_id);

        // Drain Session + RoomState from session2
        let _ = session2.rx.recv().await.unwrap();
        let state_after_reconnect = match session2.rx.recv().await.unwrap() {
            ServerMessage::RoomState(s) => s,
            other => panic!("expected RoomState, got {other:?}"),
        };
        assert!(state_after_reconnect.players[0].connected);

        // Stale socket 1 now disconnects
        mgr.disconnect(&session1.room_code, &session1.player_id, session1.conn_id)
            .await;

        // Verify player is STILL connected and room is NOT marked empty
        let entry_arc = mgr.get_room_entry(&session1.room_code).await.unwrap();
        let entry = entry_arc.lock().await;
        assert!(entry.room.players[0].connected);
        assert!(entry.room.empty_since.is_none());
    }

    #[tokio::test]
    async fn cleanup_expired_removes_empty_and_inactive_rooms_and_preserves_active() {
        let mgr = manager();

        let empty_room = mgr.create_room("EmptyHost", 2).await.unwrap();
        let active_room = mgr.create_room("ActiveHost", 2).await.unwrap();

        // Disconnect empty room's only player so `empty_since` is set
        mgr.disconnect(
            &empty_room.room_code,
            &empty_room.player_id,
            empty_room.conn_id,
        )
        .await;

        tokio::time::sleep(Duration::from_millis(30)).await;

        // Refresh active_room activity so it stays well within inactive_ttl
        mgr.set_assignment(
            &active_room.room_code,
            &active_room.player_id,
            Some(Team::Blue),
            Role::Operative,
        )
        .await
        .unwrap();

        // Empty TTL = 20ms, Inactive TTL = 60s -> only empty_room is removed
        let removed = mgr
            .cleanup_expired(Duration::from_millis(20), Duration::from_secs(60))
            .await;
        assert_eq!(removed, 1);
        assert_eq!(mgr.room_count().await, 1);
        assert!(mgr.get_room_entry(&empty_room.room_code).await.is_err());
        assert!(mgr.get_room_entry(&active_room.room_code).await.is_ok());

        // Now test inactive TTL removing even a non-empty idle room
        tokio::time::sleep(Duration::from_millis(30)).await;
        let removed_inactive = mgr
            .cleanup_expired(Duration::from_secs(60), Duration::from_millis(20))
            .await;
        assert_eq!(removed_inactive, 1);
        assert_eq!(mgr.room_count().await, 0);
    }
}

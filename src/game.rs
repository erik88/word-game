use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rand::seq::SliceRandom;
use uuid::Uuid;

use crate::protocol::{
    CardColor, CardView, ClueView, DEFAULT_TURN_TIMER_SECS, GameEvent, MAX_TURN_TIMER_SECS,
    MIN_TURN_TIMER_SECS, Phase, PlayerView, Role, RoomOptions, RoomSnapshot, Team, TeamCounts,
    TurnPhase, WinReason,
};

pub const BOARD_SIZE: usize = 25;
pub const MAX_PLAYER_NAME_CHARS: usize = 24;
pub const MAX_CLUE_WORD_CHARS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameError {
    pub code: &'static str,
    pub message: String,
}

impl GameError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for GameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for GameError {}

#[derive(Debug, Clone)]
pub struct Player {
    pub id: String,
    pub token: String,
    pub name: String,
    pub team: Option<Team>,
    pub role: Role,
    pub connected: bool,
    pub is_host: bool,
    pub seen_spymaster_round: Option<u32>,
}

impl Player {
    pub fn to_view(&self) -> PlayerView {
        PlayerView {
            id: self.id.clone(),
            name: self.name.clone(),
            team: self.team,
            role: self.role,
            connected: self.connected,
            is_host: self.is_host,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Card {
    pub index: usize,
    pub word: String,
    pub color: CardColor,
    pub revealed: bool,
    pub revealed_by: Option<String>,
}

#[derive(Debug, Clone)]
pub struct JoinOutcome {
    pub player_id: String,
    pub player_token: String,
    pub reconnected: bool,
}

#[derive(Debug, Clone)]
pub struct TurnClue {
    pub word: Option<String>,
    pub count: Option<u8>,
    pub submitted_by: String,
    pub approved_by_teams: Vec<Team>,
}

#[derive(Debug)]
pub struct Room {
    pub code: String,
    pub phase: Phase,
    pub team_count: u8,
    pub options: RoomOptions,
    pub round: u32,
    pub players: Vec<Player>,
    pub board: Vec<Card>,
    pub active_team: Option<Team>,
    pub turn: u32,
    pub turn_phase: TurnPhase,
    pub current_clue: Option<TurnClue>,
    pub guesses_this_turn: u32,
    pub turn_deadline: Option<Instant>,
    pub turn_remaining_on_pause: Option<Duration>,
    pub eliminated_teams: Vec<Team>,
    pub winner: Option<Team>,
    pub win_reason: Option<WinReason>,
    pub last_event: Option<GameEvent>,
    pub last_activity: Instant,
    pub empty_since: Option<Instant>,
    pub dev_mode: bool,
    word_pool: Arc<Vec<String>>,
    word_deck: Vec<String>,
    next_player_number: u32,
}

impl Room {
    /// Creates a new room with default options and the initial host player.
    pub fn new(
        code: String,
        host_name: &str,
        team_count: u8,
        word_pool: Arc<Vec<String>>,
    ) -> Result<(Self, JoinOutcome), GameError> {
        Self::new_with_options(
            code,
            host_name,
            team_count,
            RoomOptions::default(),
            word_pool,
        )
    }

    /// Creates a new room with custom room options and the initial host player.
    pub fn new_with_options(
        code: String,
        host_name: &str,
        team_count: u8,
        options: RoomOptions,
        word_pool: Arc<Vec<String>>,
    ) -> Result<(Self, JoinOutcome), GameError> {
        validate_team_count(team_count)?;
        let options = validate_room_options(options)?;

        let now = Instant::now();
        let mut room = Self {
            code,
            phase: Phase::Lobby,
            team_count,
            options,
            round: 0,
            players: Vec::new(),
            board: Vec::new(),
            active_team: None,
            turn: 0,
            turn_phase: TurnPhase::Guessing,
            current_clue: None,
            guesses_this_turn: 0,
            turn_deadline: None,
            turn_remaining_on_pause: None,
            eliminated_teams: Vec::new(),
            winner: None,
            win_reason: None,
            last_event: None,
            last_activity: now,
            empty_since: None,
            dev_mode: false,
            word_pool,
            word_deck: Vec::new(),
            next_player_number: 1,
        };

        let join = room.add_new_player(host_name, true);
        room.last_event = Some(GameEvent {
            message: format!("{} skapade rummet.", room.players[0].name),
            actor: Some(room.players[0].name.clone()),
            word: None,
            color: None,
        });

        Ok((room, join))
    }

    pub fn with_dev_mode(mut self, enabled: bool) -> Self {
        self.dev_mode = enabled;
        self
    }

    /// Joins an existing player by reconnect token, or adds a new player to the room.
    pub fn join_or_reconnect(
        &mut self,
        name: &str,
        player_token: Option<&str>,
    ) -> JoinOutcome {
        let now = Instant::now();
        self.last_activity = now;
        self.empty_since = None;

        if let Some(token) = player_token.map(str::trim).filter(|t| !t.is_empty())
            && let Some(player) = self.players.iter_mut().find(|p| p.token == token)
        {
            player.connected = true;
            if let Some(cleaned) = sanitize_optional_name(name) {
                player.name = cleaned;
            }
            return JoinOutcome {
                player_id: player.id.clone(),
                player_token: player.token.clone(),
                reconnected: true,
            };
        }

        // If no token matched, reclaim a disconnected player with the same name (case-insensitive).
        if let Some(cleaned) = sanitize_optional_name(name) {
            let cleaned_lower = cleaned.to_lowercase();
            if let Some(player) = self
                .players
                .iter_mut()
                .find(|p| !p.connected && p.name.to_lowercase() == cleaned_lower)
            {
                player.connected = true;
                player.name = cleaned;
                return JoinOutcome {
                    player_id: player.id.clone(),
                    player_token: player.token.clone(),
                    reconnected: true,
                };
            }
        }

        let make_host = !self.players.iter().any(|p| p.is_host);
        self.add_new_player(name, make_host)
    }

    fn add_new_player(&mut self, raw_name: &str, is_host: bool) -> JoinOutcome {
        let player_number = self.next_player_number;
        self.next_player_number = self.next_player_number.saturating_add(1);

        let name = sanitize_optional_name(raw_name)
            .unwrap_or_else(|| format!("Spelare {player_number}"));

        let id = Uuid::new_v4().to_string();
        let token = Uuid::new_v4().to_string();

        self.players.push(Player {
            id: id.clone(),
            token: token.clone(),
            name,
            team: None,
            role: Role::Operative,
            connected: true,
            is_host,
            seen_spymaster_round: None,
        });

        JoinOutcome {
            player_id: id,
            player_token: token,
            reconnected: false,
        }
    }

    /// Marks a player as disconnected while keeping their team, role, and host status for reconnect.
    pub fn disconnect_player(&mut self, player_id: &str) -> bool {
        let Some(player) = self.players.iter_mut().find(|p| p.id == player_id) else {
            return false;
        };

        player.connected = false;
        if self.players.iter().all(|p| !p.connected) && self.empty_since.is_none() {
            self.empty_since = Some(Instant::now());
        }
        true
    }

    /// Explicitly removes a player from the room, transferring host if needed.
    pub fn leave_player(&mut self, player_id: &str) -> bool {
        let Some(pos) = self.players.iter().position(|p| p.id == player_id) else {
            return false;
        };

        let removed = self.players.remove(pos);
        self.last_activity = Instant::now();

        if removed.is_host && !self.players.is_empty() {
            if let Some(next_host) = self.players.iter_mut().find(|p| p.connected) {
                next_host.is_host = true;
            } else if let Some(first) = self.players.first_mut() {
                first.is_host = true;
            }
        }

        if self.players.iter().all(|p| !p.connected) && self.empty_since.is_none() {
            self.empty_since = Some(Instant::now());
        }

        true
    }

    /// Allows the host to remove a disconnected player from the room.
    pub fn kick_player(&mut self, host_id: &str, target_id: &str) -> Result<(), GameError> {
        let host_name = {
            let host = self.find_player(host_id)?;
            if !host.is_host {
                return Err(GameError::new(
                    "not_host",
                    "Endast värden kan ta bort spelare.",
                ));
            }
            host.name.clone()
        };

        if host_id == target_id {
            return Err(GameError::new(
                "cannot_kick_self",
                "Du kan inte ta bort dig själv.",
            ));
        }

        let Some(pos) = self.players.iter().position(|p| p.id == target_id) else {
            return Err(GameError::new(
                "player_not_found",
                "Spelaren hittades inte i rummet.",
            ));
        };

        if self.players[pos].connected {
            return Err(GameError::new(
                "player_still_connected",
                "Endast frånkopplade spelare kan tas bort.",
            ));
        }

        let removed = self.players.remove(pos);
        self.last_event = Some(GameEvent {
            message: format!("Värden ({host_name}) tog bort {}.", removed.name),
            actor: Some(host_name),
            word: None,
            color: None,
        });
        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn set_team_count(&mut self, player_id: &str, team_count: u8) -> Result<(), GameError> {
        let player = self.find_player(player_id)?;
        if !player.is_host {
            return Err(GameError::new(
                "not_host",
                "Endast värden kan ändra antal lag.",
            ));
        }

        if self.phase == Phase::Playing {
            return Err(GameError::new(
                "invalid_phase",
                "Antal lag kan inte ändras under pågående omgång.",
            ));
        }

        validate_team_count(team_count)?;

        if self.team_count == 3 && team_count == 2 {
            for p in &mut self.players {
                if p.team == Some(Team::Green) {
                    p.team = None;
                    p.role = Role::Operative;
                }
            }
        }

        self.team_count = team_count;
        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn set_room_options(
        &mut self,
        player_id: &str,
        options: RoomOptions,
    ) -> Result<(), GameError> {
        let player = self.find_player(player_id)?;
        if !player.is_host {
            return Err(GameError::new(
                "not_host",
                "Endast värden kan ändra rumsinställningar.",
            ));
        }

        if self.phase == Phase::Playing {
            return Err(GameError::new(
                "invalid_phase",
                "Inställningar kan inte ändras under pågående omgång.",
            ));
        }

        self.options = validate_room_options(options)?;
        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn set_assignment(
        &mut self,
        player_id: &str,
        team: Option<Team>,
        role: Role,
    ) -> Result<(), GameError> {
        if team == Some(Team::Green) && self.team_count != 3 {
            return Err(GameError::new(
                "invalid_team",
                "Grönt lag är endast tillgängligt i 3-lagsläge.",
            ));
        }

        let normalized_role = if team.is_none() {
            Role::Operative
        } else {
            role
        };

        let phase = self.phase;
        let round = self.round;
        let dev_mode = self.dev_mode;
        let eliminated_teams = self.eliminated_teams.clone();

        let player = self.find_player_mut(player_id)?;

        match phase {
            Phase::Lobby | Phase::Finished => {
                player.team = team;
                player.role = normalized_role;
            }
            Phase::Playing => {
                if !dev_mode {
                    if player.seen_spymaster_round == Some(round)
                        && team.is_some()
                        && normalized_role == Role::Operative
                    {
                        return Err(GameError::new(
                            "spymaster_locked",
                            "Du har redan sett lagledarkartan denna omgång.",
                        ));
                    }

                    if let (Some(current_team), Some(target_team)) = (player.team, team)
                        && current_team != target_team
                    {
                        return Err(GameError::new(
                            "team_change_locked",
                            "Du kan inte byta lag under pågående omgång.",
                        ));
                    }

                    if player.team.is_none()
                        && let Some(target_team) = team
                        && eliminated_teams.contains(&target_team)
                    {
                        return Err(GameError::new(
                            "team_eliminated",
                            "Det laget är utslaget denna omgång.",
                        ));
                    }
                }

                player.team = team;
                player.role = normalized_role;

                if !dev_mode && team.is_some() && normalized_role == Role::Spymaster {
                    player.seen_spymaster_round = Some(round);
                }
            }
        }

        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn start_game(&mut self, player_id: &str) -> Result<(), GameError> {
        let player = self.find_player(player_id)?;
        if !player.is_host {
            return Err(GameError::new(
                "not_host",
                "Endast värden kan starta spelet.",
            ));
        }

        if self.phase == Phase::Playing {
            return Err(GameError::new("invalid_phase", "Omgången pågår redan."));
        }

        if self.dev_mode {
            // In dev mode, allow solo start and auto-place an unassigned host as Blue Operative
            // so a single browser tab lands directly on an active, clickable board.
            if let Some(host) = self.players.iter_mut().find(|p| p.id == player_id)
                && host.team.is_none()
            {
                host.team = Some(Team::Blue);
                host.role = Role::Operative;
            }
        } else {
            for team in self.participating_teams() {
                let has_operative = self
                    .players
                    .iter()
                    .any(|p| p.team == Some(team) && p.role == Role::Operative);
                if !has_operative {
                    return Err(GameError::new(
                        "missing_operative",
                        format!(
                            "{} behöver minst en spelare för att starta.",
                            team.team_label_sv()
                        ),
                    ));
                }
                if self.options.requires_in_app_clue() {
                    let has_spymaster = self
                        .players
                        .iter()
                        .any(|p| p.team == Some(team) && p.role == Role::Spymaster);
                    if !has_spymaster {
                        return Err(GameError::new(
                            "missing_spymaster",
                            format!(
                                "{} behöver minst en lagledare när ledtrådar ges i appen.",
                                team.team_label_sv()
                            ),
                        ));
                    }
                }
            }
        }

        let words = self.draw_board_words();
        let colors = self.build_shuffled_colors();

        self.board = words
            .into_iter()
            .zip(colors)
            .enumerate()
            .map(|(index, (word, color))| Card {
                index,
                word,
                color,
                revealed: false,
                revealed_by: None,
            })
            .collect();

        self.round = self.round.saturating_add(1);
        self.phase = Phase::Playing;
        self.active_team = Some(Team::Blue);
        self.turn = 1;
        self.eliminated_teams.clear();
        self.winner = None;
        self.win_reason = None;
        self.reset_turn_state();

        for p in &mut self.players {
            if p.role == Role::Spymaster && p.team.is_some() {
                p.seen_spymaster_round = Some(self.round);
            }
        }

        self.last_event = Some(GameEvent {
            message: format!("Omgång {} startade! Blått lag börjar.", self.round),
            actor: None,
            word: None,
            color: None,
        });
        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn submit_clue(
        &mut self,
        player_id: &str,
        raw_word: Option<String>,
        count: Option<u8>,
        turn: u32,
    ) -> Result<(), GameError> {
        if self.phase != Phase::Playing {
            return Err(GameError::new(
                "invalid_phase",
                "Ingen aktiv omgång pågår.",
            ));
        }

        if !self.options.requires_in_app_clue() {
            return Err(GameError::new(
                "clues_not_enabled",
                "Ledtrådar i appen är inte aktiverat i detta rum.",
            ));
        }

        if turn != self.turn {
            return Err(GameError::new(
                "stale_turn",
                "Turen har redan gått vidare.",
            ));
        }

        if self.turn_phase != TurnPhase::WaitingForClue {
            return Err(GameError::new(
                "clue_already_submitted",
                "En ledtråd har redan skickats för denna tur.",
            ));
        }

        let (player_name, player_role, player_team) = {
            let p = self.find_player(player_id)?;
            (p.name.clone(), p.role, p.team)
        };

        let Some(active_team) = self.active_team else {
            return Err(GameError::new(
                "invalid_phase",
                "Det finns inget aktivt lag just nu.",
            ));
        };

        if player_role != Role::Spymaster
            || player_team != Some(active_team)
            || self.eliminated_teams.contains(&active_team)
        {
            return Err(GameError::new(
                "cannot_submit_clue",
                "Endast det aktiva lagets lagledare kan skicka en ledtråd.",
            ));
        }

        let cleaned_word = if self.options.written_clues {
            let word = raw_word
                .as_deref()
                .and_then(sanitize_clue_word)
                .ok_or_else(|| GameError::new("invalid_clue", "Skriv en giltig ledtråd."))?;
            Some(word)
        } else {
            None
        };

        let validated_count = if self.options.clue_count_in_app {
            let n = count.ok_or_else(|| {
                GameError::new("invalid_clue_count", "Ange antal ord att gissa.")
            })?;
            if !(1..=BOARD_SIZE as u8).contains(&n) {
                return Err(GameError::new(
                    "invalid_clue_count",
                    "Antal ord måste vara mellan 1 och 25.",
                ));
            }
            Some(n)
        } else {
            None
        };

        self.current_clue = Some(TurnClue {
            word: cleaned_word.clone(),
            count: validated_count,
            submitted_by: player_name.clone(),
            approved_by_teams: Vec::new(),
        });

        let needs_approval = self.options.written_clues
            && self.options.clue_approval
            && !self.required_approval_teams().is_empty();

        if needs_approval {
            self.turn_phase = TurnPhase::PendingApproval;
            self.pause_turn_timer();
            self.last_event = Some(GameEvent {
                message: format!(
                    "{player_name} ({}) skickade en ledtråd för godkännande.",
                    active_team.team_label_sv()
                ),
                actor: Some(player_name),
                word: None,
                color: None,
            });
        } else {
            self.turn_phase = TurnPhase::Guessing;
            let clue_desc = format_clue_description(cleaned_word.as_deref(), validated_count);
            self.last_event = Some(GameEvent {
                message: format!(
                    "{player_name} ({}) gav ledtråden {clue_desc}.",
                    active_team.team_label_sv()
                ),
                actor: Some(player_name),
                word: None,
                color: None,
            });
        }

        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn review_clue(
        &mut self,
        player_id: &str,
        approve: bool,
        turn: u32,
    ) -> Result<(), GameError> {
        if self.phase != Phase::Playing {
            return Err(GameError::new(
                "invalid_phase",
                "Ingen aktiv omgång pågår.",
            ));
        }

        if turn != self.turn {
            return Err(GameError::new(
                "stale_turn",
                "Turen har redan gått vidare.",
            ));
        }

        if self.turn_phase != TurnPhase::PendingApproval {
            return Err(GameError::new(
                "no_pending_clue",
                "Det finns ingen ledtråd att granska just nu.",
            ));
        }

        let (player_name, player_role, player_team) = {
            let p = self.find_player(player_id)?;
            (p.name.clone(), p.role, p.team)
        };

        let required = self.required_approval_teams();
        let Some(team) = player_team else {
            return Err(GameError::new(
                "cannot_review_clue",
                "Endast motståndarlagens lagledare kan granska ledtråden.",
            ));
        };

        if player_role != Role::Spymaster || !required.contains(&team) {
            return Err(GameError::new(
                "cannot_review_clue",
                "Endast motståndarlagens lagledare kan granska ledtråden.",
            ));
        }

        let Some(active_team) = self.active_team else {
            return Err(GameError::new(
                "invalid_phase",
                "Det finns inget aktivt lag just nu.",
            ));
        };

        if approve {
            let Some(clue) = self.current_clue.as_mut() else {
                return Err(GameError::new(
                    "no_pending_clue",
                    "Det finns ingen ledtråd att granska just nu.",
                ));
            };
            if clue.approved_by_teams.contains(&team) {
                return Err(GameError::new(
                    "already_approved",
                    "Ditt lag har redan godkänt ledtråden.",
                ));
            }
            clue.approved_by_teams.push(team);

            let all_approved = required.iter().all(|t| clue.approved_by_teams.contains(t));
            let clue_desc = format_clue_description(clue.word.as_deref(), clue.count);

            if all_approved {
                self.turn_phase = TurnPhase::Guessing;
                self.resume_turn_timer();
                self.last_event = Some(GameEvent {
                    message: format!(
                        "Ledtråden {clue_desc} godkändes! {} får nu gissa.",
                        active_team.team_label_sv()
                    ),
                    actor: Some(player_name),
                    word: None,
                    color: None,
                });
            } else {
                self.last_event = Some(GameEvent {
                    message: format!(
                        "{player_name} ({}) godkände ledtråden. Väntar på övriga lagledare.",
                        team.team_label_sv()
                    ),
                    actor: Some(player_name),
                    word: None,
                    color: None,
                });
            }
        } else {
            self.current_clue = None;
            self.turn_phase = TurnPhase::WaitingForClue;
            self.resume_turn_timer();
            self.last_event = Some(GameEvent {
                message: format!(
                    "{player_name} ({}) nekade ledtråden. {} får skriva en ny ledtråd.",
                    team.team_label_sv(),
                    active_team.team_label_sv()
                ),
                actor: Some(player_name),
                word: None,
                color: None,
            });
        }

        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn reveal_card(
        &mut self,
        player_id: &str,
        index: usize,
        turn: u32,
    ) -> Result<(), GameError> {
        if self.phase != Phase::Playing {
            return Err(GameError::new(
                "invalid_phase",
                "Ingen aktiv omgång pågår.",
            ));
        }

        let (player_name, player_role, player_team) = {
            let p = self.find_player(player_id)?;
            (p.name.clone(), p.role, p.team)
        };

        if turn != self.turn {
            return Err(GameError::new(
                "stale_turn",
                "Turen har redan gått vidare.",
            ));
        }

        if player_role != Role::Operative {
            return Err(GameError::new(
                "spymaster_cannot_click",
                "Lagledare får inte klicka på ord.",
            ));
        }

        let Some(active_team) = self.active_team else {
            return Err(GameError::new(
                "invalid_phase",
                "Det finns inget aktivt lag just nu.",
            ));
        };

        if player_team != Some(active_team) || self.eliminated_teams.contains(&active_team) {
            return Err(GameError::new(
                "not_your_turn",
                "Det är inte ditt lags tur.",
            ));
        }

        match self.turn_phase {
            TurnPhase::WaitingForClue => {
                return Err(GameError::new(
                    "waiting_for_clue",
                    "Vänta på att lagledaren ger en ledtråd först.",
                ));
            }
            TurnPhase::PendingApproval => {
                return Err(GameError::new(
                    "clue_not_approved",
                    "Ledtråden väntar på godkännande från motståndarnas lagledare.",
                ));
            }
            TurnPhase::Guessing => {}
        }

        let guess_limit = if self.options.clue_count_in_app && self.options.limit_guesses {
            self.current_clue.as_ref().and_then(|c| c.count)
        } else {
            None
        };

        if let Some(limit) = guess_limit
            && self.guesses_this_turn >= u32::from(limit)
        {
            return Err(GameError::new(
                "guess_limit_reached",
                "Ni har redan använt alla gissningar för denna tur.",
            ));
        }

        let Some(card) = self.board.get_mut(index) else {
            return Err(GameError::new("invalid_card", "Ogiltigt ord."));
        };

        if card.revealed {
            return Err(GameError::new("already_revealed", "Ordet är redan valt."));
        }

        card.revealed = true;
        card.revealed_by = Some(player_name.clone());
        let word = card.word.clone();
        let color = card.color;
        self.guesses_this_turn = self.guesses_this_turn.saturating_add(1);

        let message = match color {
            CardColor::Black => {
                if !self.eliminated_teams.contains(&active_team) {
                    self.eliminated_teams.push(active_team);
                }
                let remaining_teams: Vec<Team> = self
                    .participating_teams()
                    .into_iter()
                    .filter(|t| !self.eliminated_teams.contains(t))
                    .collect();

                if remaining_teams.len() == 1 {
                    let winner = remaining_teams[0];
                    self.finish_game(winner, WinReason::OpponentsEliminated);
                    format!(
                        "{player_name} valde det svarta ordet \"{word}\"! {} är utslaget och {} vinner!",
                        active_team.team_label_sv(),
                        winner.team_label_sv()
                    )
                } else {
                    let next_team = self.advance_turn_from(active_team);
                    format!(
                        "{player_name} valde det svarta ordet \"{word}\"! {} är utslaget. Nu är det {}s tur.",
                        active_team.team_label_sv(),
                        next_team
                            .map(Team::team_label_sv)
                            .unwrap_or("nästa lag")
                    )
                }
            }
            CardColor::Blue | CardColor::Red | CardColor::Green => {
                let winning_team = self.participating_teams().into_iter().find(|&team| {
                    !self.eliminated_teams.contains(&team) && self.remaining_words_for(team) == 0
                });

                if let Some(winner) = winning_team {
                    self.finish_game(winner, WinReason::AllWordsFound);
                    format!(
                        "{player_name} valde \"{word}\" ({}). {} hittade alla sina ord och vinner!",
                        color.label_sv(),
                        winner.team_label_sv()
                    )
                } else if color.team() == Some(active_team) {
                    if let Some(limit) = guess_limit
                        && self.guesses_this_turn >= u32::from(limit)
                    {
                        let next_team = self.advance_turn_from(active_team);
                        format!(
                            "{player_name} valde \"{word}\" ({}). Rätt! Max antal gissningar ({limit}) uppnått — turen går vidare till {}.",
                            color.label_sv(),
                            next_team
                                .map(Team::team_label_sv)
                                .unwrap_or("nästa lag")
                        )
                    } else {
                        format!(
                            "{player_name} valde \"{word}\" ({}). Rätt! {} fortsätter.",
                            color.label_sv(),
                            active_team.team_label_sv()
                        )
                    }
                } else {
                    let next_team = self.advance_turn_from(active_team);
                    format!(
                        "{player_name} valde \"{word}\" ({}). Turen går vidare till {}.",
                        color.label_sv(),
                        next_team
                            .map(Team::team_label_sv)
                            .unwrap_or("nästa lag")
                    )
                }
            }
            CardColor::Neutral => {
                let next_team = self.advance_turn_from(active_team);
                format!(
                    "{player_name} valde \"{word}\" (neutralt). Turen går vidare till {}.",
                    next_team
                        .map(Team::team_label_sv)
                        .unwrap_or("nästa lag")
                )
            }
        };

        self.last_event = Some(GameEvent {
            message,
            actor: Some(player_name),
            word: Some(word),
            color: Some(color),
        });
        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn end_turn(&mut self, player_id: &str, turn: u32) -> Result<(), GameError> {
        if self.phase != Phase::Playing {
            return Err(GameError::new(
                "invalid_phase",
                "Ingen aktiv omgång pågår.",
            ));
        }

        let (player_name, player_role, player_team) = {
            let p = self.find_player(player_id)?;
            (p.name.clone(), p.role, p.team)
        };

        if turn != self.turn {
            return Err(GameError::new(
                "stale_turn",
                "Turen har redan gått vidare.",
            ));
        }

        if player_role != Role::Operative {
            return Err(GameError::new(
                "spymaster_cannot_click",
                "Lagledare kan inte avsluta turen.",
            ));
        }

        let Some(active_team) = self.active_team else {
            return Err(GameError::new(
                "invalid_phase",
                "Det finns inget aktivt lag just nu.",
            ));
        };

        if player_team != Some(active_team) || self.eliminated_teams.contains(&active_team) {
            return Err(GameError::new(
                "not_your_turn",
                "Det är inte ditt lags tur.",
            ));
        }

        if self.turn_phase != TurnPhase::Guessing {
            return Err(GameError::new(
                "waiting_for_clue",
                "Vänta på att ledtråden är klar innan turen kan avslutas.",
            ));
        }

        let next_team = self.advance_turn_from(active_team);
        self.last_event = Some(GameEvent {
            message: format!(
                "{player_name} avslutade turen. Nu är det {}s tur.",
                next_team
                    .map(Team::team_label_sv)
                    .unwrap_or("nästa lag")
            ),
            actor: Some(player_name),
            word: None,
            color: None,
        });
        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn force_end_turn(&mut self, player_id: &str) -> Result<(), GameError> {
        let host_name = {
            let p = self.find_player(player_id)?;
            if !p.is_host {
                return Err(GameError::new(
                    "not_host",
                    "Endast värden kan tvinga turbyte.",
                ));
            }
            p.name.clone()
        };

        if self.phase != Phase::Playing {
            return Err(GameError::new(
                "invalid_phase",
                "Ingen aktiv omgång pågår.",
            ));
        }

        let Some(active_team) = self.active_team else {
            return Err(GameError::new(
                "invalid_phase",
                "Det finns inget aktivt lag just nu.",
            ));
        };

        let next_team = self.advance_turn_from(active_team);
        self.last_event = Some(GameEvent {
            message: format!(
                "Värden ({host_name}) bytte tur till {}.",
                next_team
                    .map(Team::team_label_sv)
                    .unwrap_or("nästa lag")
            ),
            actor: Some(host_name),
            word: None,
            color: None,
        });
        self.last_activity = Instant::now();
        Ok(())
    }

    pub fn return_to_lobby(&mut self, player_id: &str) -> Result<(), GameError> {
        let host_name = {
            let p = self.find_player(player_id)?;
            if !p.is_host {
                return Err(GameError::new(
                    "not_host",
                    "Endast värden kan återgå till lobbyn.",
                ));
            }
            p.name.clone()
        };

        if self.phase == Phase::Lobby {
            return Err(GameError::new(
                "invalid_phase",
                "Rummet är redan i lobbyn.",
            ));
        }

        self.phase = Phase::Lobby;
        self.board.clear();
        self.active_team = None;
        self.turn_phase = TurnPhase::Guessing;
        self.current_clue = None;
        self.guesses_this_turn = 0;
        self.turn_deadline = None;
        self.turn_remaining_on_pause = None;
        self.winner = None;
        self.win_reason = None;
        self.eliminated_teams.clear();
        self.last_event = Some(GameEvent {
            message: format!("Värden ({host_name}) återvände till lobbyn."),
            actor: Some(host_name),
            word: None,
            color: None,
        });
        self.last_activity = Instant::now();
        Ok(())
    }

    /// Expires the current turn if the timer is still active for `(expected_round, expected_turn)`.
    pub fn expire_turn_if_due(&mut self, expected_round: u32, expected_turn: u32) -> bool {
        if self.phase != Phase::Playing
            || self.round != expected_round
            || self.turn != expected_turn
        {
            return false;
        }
        if !self.options.turn_timer_enabled || self.turn_phase == TurnPhase::PendingApproval {
            return false;
        }
        let Some(deadline) = self.turn_deadline else {
            return false;
        };
        if Instant::now() < deadline {
            return false;
        }
        let Some(active_team) = self.active_team else {
            return false;
        };

        let next_team = self.advance_turn_from(active_team);
        self.last_event = Some(GameEvent {
            message: format!(
                "Tiden gick ut för {}! Nu är det {}s tur.",
                active_team.team_label_sv(),
                next_team
                    .map(Team::team_label_sv)
                    .unwrap_or("nästa lag")
            ),
            actor: None,
            word: None,
            color: None,
        });
        self.last_activity = Instant::now();
        true
    }

    /// Produces a player-specific snapshot ensuring unrevealed card colors and unapproved clues are never leaked.
    pub fn snapshot_for(&self, player_id: &str) -> RoomSnapshot {
        let viewer = self.players.iter().find(|p| p.id == player_id);
        let viewer_is_spymaster =
            viewer.is_some_and(|v| v.role == Role::Spymaster && v.team.is_some());

        let can_see_unrevealed_colors = self.phase == Phase::Finished || viewer_is_spymaster;

        let board = self
            .board
            .iter()
            .map(|card| CardView {
                index: card.index,
                word: card.word.clone(),
                revealed: card.revealed,
                color: if card.revealed || can_see_unrevealed_colors {
                    Some(card.color)
                } else {
                    None
                },
                revealed_by: card.revealed_by.clone(),
            })
            .collect();

        let remaining = TeamCounts {
            blue: self.remaining_words_for(Team::Blue),
            red: self.remaining_words_for(Team::Red),
            green: if self.team_count == 3 {
                Some(self.remaining_words_for(Team::Green))
            } else {
                None
            },
        };

        let can_act = self.phase == Phase::Playing
            && self.turn_phase == TurnPhase::Guessing
            && viewer.is_some_and(|v| {
                v.role == Role::Operative
                    && v.team == self.active_team
                    && self
                        .active_team
                        .is_some_and(|t| !self.eliminated_teams.contains(&t))
            });

        let can_submit_clue = self.phase == Phase::Playing
            && self.options.requires_in_app_clue()
            && self.turn_phase == TurnPhase::WaitingForClue
            && viewer.is_some_and(|v| {
                v.role == Role::Spymaster
                    && v.team == self.active_team
                    && self
                        .active_team
                        .is_some_and(|t| !self.eliminated_teams.contains(&t))
            });

        let required_approval_teams = self.required_approval_teams();
        let can_approve_clue = self.phase == Phase::Playing
            && self.turn_phase == TurnPhase::PendingApproval
            && viewer.is_some_and(|v| {
                v.role == Role::Spymaster
                    && v.team.is_some_and(|t| {
                        required_approval_teams.contains(&t)
                            && self
                                .current_clue
                                .as_ref()
                                .is_some_and(|c| !c.approved_by_teams.contains(&t))
                    })
            });

        let clue = if self.phase != Phase::Playing {
            None
        } else {
            self.current_clue.as_ref().and_then(|c| {
                let visible = match self.turn_phase {
                    TurnPhase::Guessing => true,
                    TurnPhase::PendingApproval => viewer_is_spymaster,
                    TurnPhase::WaitingForClue => false,
                };
                if visible {
                    let hide_count_for_opposing_review = self.turn_phase
                        == TurnPhase::PendingApproval
                        && viewer.is_some_and(|v| v.team != self.active_team);
                    Some(ClueView {
                        word: c.word.clone(),
                        count: if hide_count_for_opposing_review {
                            None
                        } else {
                            c.count
                        },
                        submitted_by: c.submitted_by.clone(),
                        approved_by_teams: c.approved_by_teams.clone(),
                        required_approval_teams: required_approval_teams.clone(),
                    })
                } else {
                    None
                }
            })
        };

        let turn_timer_paused = self.phase == Phase::Playing
            && self.options.turn_timer_enabled
            && self.turn_remaining_on_pause.is_some();

        let turn_remaining_ms = if self.phase == Phase::Playing && self.options.turn_timer_enabled {
            if let Some(rem) = self.turn_remaining_on_pause {
                Some(rem.as_millis() as u64)
            } else {
                self.turn_deadline
                    .map(|deadline| deadline.saturating_duration_since(Instant::now()).as_millis() as u64)
            }
        } else {
            None
        };

        RoomSnapshot {
            room_code: self.code.clone(),
            phase: self.phase,
            team_count: self.team_count,
            round: self.round,
            word_pool_size: self.word_pool.len(),
            you_id: player_id.to_owned(),
            players: self.players.iter().map(Player::to_view).collect(),
            board,
            active_team: self.active_team,
            turn: self.turn,
            guesses_this_turn: self.guesses_this_turn,
            remaining,
            eliminated_teams: self.eliminated_teams.clone(),
            winner: self.winner,
            win_reason: self.win_reason,
            last_event: self.last_event.clone(),
            can_click: can_act,
            can_end_turn: can_act,
            options: self.options,
            turn_phase: self.turn_phase,
            clue,
            can_submit_clue,
            can_approve_clue,
            turn_remaining_ms,
            turn_timer_paused,
            dev_mode: self.dev_mode,
        }
    }

    pub fn is_expired(&self, empty_ttl: Duration, inactive_ttl: Duration) -> bool {
        self.empty_since
            .is_some_and(|since| since.elapsed() >= empty_ttl)
            || self.last_activity.elapsed() >= inactive_ttl
    }

    pub fn participating_teams(&self) -> Vec<Team> {
        if self.team_count == 3 {
            vec![Team::Blue, Team::Red, Team::Green]
        } else {
            vec![Team::Blue, Team::Red]
        }
    }

    pub fn remaining_words_for(&self, team: Team) -> u8 {
        self.board
            .iter()
            .filter(|card| !card.revealed && card.color.team() == Some(team))
            .count() as u8
    }

    fn advance_turn_from(&mut self, current: Team) -> Option<Team> {
        let next = self.next_non_eliminated_team(current);
        self.active_team = next;
        self.turn = self.turn.saturating_add(1);
        self.reset_turn_state();
        next
    }

    fn reset_turn_state(&mut self) {
        self.guesses_this_turn = 0;
        self.current_clue = None;
        self.turn_phase = if self.options.requires_in_app_clue() {
            TurnPhase::WaitingForClue
        } else {
            TurnPhase::Guessing
        };
        self.turn_remaining_on_pause = None;
        self.turn_deadline = if self.phase == Phase::Playing && self.options.turn_timer_enabled {
            Some(Instant::now() + Duration::from_secs(u64::from(self.options.turn_timer_secs)))
        } else {
            None
        };
    }

    fn finish_game(&mut self, winner: Team, reason: WinReason) {
        self.winner = Some(winner);
        self.win_reason = Some(reason);
        self.phase = Phase::Finished;
        self.active_team = None;
        self.turn_phase = TurnPhase::Guessing;
        self.current_clue = None;
        self.turn_deadline = None;
        self.turn_remaining_on_pause = None;
    }

    fn pause_turn_timer(&mut self) {
        if let Some(deadline) = self.turn_deadline.take() {
            self.turn_remaining_on_pause = Some(deadline.saturating_duration_since(Instant::now()));
        }
    }

    fn resume_turn_timer(&mut self) {
        if let Some(remaining) = self.turn_remaining_on_pause.take()
            && self.phase == Phase::Playing
            && self.options.turn_timer_enabled
        {
            self.turn_deadline = Some(Instant::now() + remaining);
        }
    }

    fn required_approval_teams(&self) -> Vec<Team> {
        let Some(active_team) = self.active_team else {
            return Vec::new();
        };
        self.participating_teams()
            .into_iter()
            .filter(|t| *t != active_team && !self.eliminated_teams.contains(t))
            .collect()
    }

    fn next_non_eliminated_team(&self, current: Team) -> Option<Team> {
        let teams = self.participating_teams();
        let current_idx = teams.iter().position(|&t| t == current)?;
        for offset in 1..=teams.len() {
            let candidate = teams[(current_idx + offset) % teams.len()];
            if !self.eliminated_teams.contains(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    fn draw_board_words(&mut self) -> Vec<String> {
        let mut rng = rand::thread_rng();
        let prev_board_words: HashSet<String> =
            self.board.iter().map(|c| c.word.clone()).collect();

        let mut drawn = Vec::with_capacity(BOARD_SIZE);
        let mut drawn_set = HashSet::with_capacity(BOARD_SIZE);

        while drawn.len() < BOARD_SIZE {
            let Some(word) = self.word_deck.pop() else {
                break;
            };
            if drawn_set.insert(word.clone()) {
                drawn.push(word);
            }
        }

        if drawn.len() < BOARD_SIZE {
            let mut fresh: Vec<String> = self
                .word_pool
                .iter()
                .filter(|w| !drawn_set.contains(*w) && !prev_board_words.contains(*w))
                .cloned()
                .collect();
            let mut recent: Vec<String> = self
                .word_pool
                .iter()
                .filter(|w| !drawn_set.contains(*w) && prev_board_words.contains(*w))
                .cloned()
                .collect();

            fresh.shuffle(&mut rng);
            recent.shuffle(&mut rng);

            // Place `recent` at the bottom and `fresh` on top so `pop()` draws `fresh` first.
            self.word_deck.clear();
            self.word_deck.extend(recent);
            self.word_deck.extend(fresh);

            while drawn.len() < BOARD_SIZE {
                let Some(word) = self.word_deck.pop() else {
                    break;
                };
                if drawn_set.insert(word.clone()) {
                    drawn.push(word);
                }
            }
        }

        drawn
    }

    fn build_shuffled_colors(&self) -> Vec<CardColor> {
        let mut colors = Vec::with_capacity(BOARD_SIZE);
        colors.extend(std::iter::repeat_n(CardColor::Blue, 9));
        colors.extend(std::iter::repeat_n(CardColor::Red, 8));
        if self.team_count == 3 {
            colors.extend(std::iter::repeat_n(CardColor::Green, 7));
        } else {
            colors.extend(std::iter::repeat_n(CardColor::Neutral, 7));
        }
        colors.push(CardColor::Black);

        let mut rng = rand::thread_rng();
        colors.shuffle(&mut rng);
        colors
    }

    fn find_player(&self, player_id: &str) -> Result<&Player, GameError> {
        self.players
            .iter()
            .find(|p| p.id == player_id)
            .ok_or_else(|| GameError::new("player_not_found", "Spelaren hittades inte i rummet."))
    }

    fn find_player_mut(&mut self, player_id: &str) -> Result<&mut Player, GameError> {
        self.players
            .iter_mut()
            .find(|p| p.id == player_id)
            .ok_or_else(|| GameError::new("player_not_found", "Spelaren hittades inte i rummet."))
    }
}

fn validate_team_count(team_count: u8) -> Result<(), GameError> {
    if team_count == 2 || team_count == 3 {
        Ok(())
    } else {
        Err(GameError::new(
            "invalid_team_count",
            "Antal lag måste vara 2 eller 3.",
        ))
    }
}

fn validate_room_options(options: RoomOptions) -> Result<RoomOptions, GameError> {
    let mut normalized = options.normalized();
    if normalized.turn_timer_enabled {
        if !(MIN_TURN_TIMER_SECS..=MAX_TURN_TIMER_SECS).contains(&normalized.turn_timer_secs) {
            return Err(GameError::new(
                "invalid_timer_duration",
                "Timern måste vara mellan 1 sekund och 60 minuter.",
            ));
        }
    } else if !(MIN_TURN_TIMER_SECS..=MAX_TURN_TIMER_SECS).contains(&normalized.turn_timer_secs) {
        normalized.turn_timer_secs = DEFAULT_TURN_TIMER_SECS;
    }
    Ok(normalized)
}

fn sanitize_optional_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PLAYER_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn sanitize_clue_word(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_CLUE_WORD_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn format_clue_description(word: Option<&str>, count: Option<u8>) -> String {
    match (word, count) {
        (Some(w), Some(n)) => format!("\"{w}\" ({n})"),
        (Some(w), None) => format!("\"{w}\""),
        (None, Some(n)) => format!("{n} ord"),
        (None, None) => "ledtråd".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::load_default_words;

    fn test_pool() -> Arc<Vec<String>> {
        Arc::new(load_default_words().expect("default words"))
    }

    fn setup_two_team_playing_room() -> (Room, String, String, String, String) {
        let (mut room, host) =
            Room::new("ABCDE".into(), "Alice", 2, test_pool()).expect("create room");
        let p2 = room.join_or_reconnect("Bob", None);
        let p3 = room.join_or_reconnect("Carla", None);
        let p4 = room.join_or_reconnect("David", None);

        // Alice = Blue Spymaster, Bob = Blue Operative, Carla = Red Operative, David = Spectator
        room.set_assignment(&host.player_id, Some(Team::Blue), Role::Spymaster)
            .unwrap();
        room.set_assignment(&p2.player_id, Some(Team::Blue), Role::Operative)
            .unwrap();
        room.set_assignment(&p3.player_id, Some(Team::Red), Role::Operative)
            .unwrap();
        room.start_game(&host.player_id).unwrap();

        (room, host.player_id, p2.player_id, p3.player_id, p4.player_id)
    }

    fn setup_three_team_playing_room() -> (Room, String, String, String) {
        let (mut room, blue) =
            Room::new("THREE".into(), "BlåSpelare", 3, test_pool()).expect("create room");
        let red = room.join_or_reconnect("RödSpelare", None);
        let green = room.join_or_reconnect("GrönSpelare", None);

        room.set_assignment(&blue.player_id, Some(Team::Blue), Role::Operative)
            .unwrap();
        room.set_assignment(&red.player_id, Some(Team::Red), Role::Operative)
            .unwrap();
        room.set_assignment(&green.player_id, Some(Team::Green), Role::Operative)
            .unwrap();
        room.start_game(&blue.player_id).unwrap();

        (room, blue.player_id, red.player_id, green.player_id)
    }

    #[test]
    fn two_team_board_has_9_blue_8_red_7_neutral_1_black() {
        let (room, _, _, _, _) = setup_two_team_playing_room();
        assert_eq!(room.board.len(), 25);

        let blue = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Blue)
            .count();
        let red = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Red)
            .count();
        let neutral = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Neutral)
            .count();
        let black = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Black)
            .count();
        let green = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Green)
            .count();

        assert_eq!(blue, 9);
        assert_eq!(red, 8);
        assert_eq!(neutral, 7);
        assert_eq!(black, 1);
        assert_eq!(green, 0);

        let unique_words: HashSet<&str> = room.board.iter().map(|c| c.word.as_str()).collect();
        assert_eq!(unique_words.len(), 25);
    }

    #[test]
    fn three_team_board_has_9_blue_8_red_7_green_1_black() {
        let (room, _, _, _) = setup_three_team_playing_room();
        assert_eq!(room.board.len(), 25);

        let blue = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Blue)
            .count();
        let red = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Red)
            .count();
        let green = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Green)
            .count();
        let black = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Black)
            .count();
        let neutral = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Neutral)
            .count();

        assert_eq!(blue, 9);
        assert_eq!(red, 8);
        assert_eq!(green, 7);
        assert_eq!(black, 1);
        assert_eq!(neutral, 0);
    }

    #[test]
    fn snapshot_hides_unrevealed_colors_from_operatives_and_spectators_but_shows_spymaster_and_finished()
    {
        let (mut room, spymaster_id, blue_op_id, _, spectator_id) = setup_two_team_playing_room();

        let spymaster_snap = room.snapshot_for(&spymaster_id);
        let op_snap = room.snapshot_for(&blue_op_id);
        let spec_snap = room.snapshot_for(&spectator_id);

        assert!(spymaster_snap.board.iter().all(|c| c.color.is_some()));
        assert!(!spymaster_snap.can_click);
        assert!(!spymaster_snap.can_end_turn);

        assert!(op_snap.board.iter().all(|c| c.color.is_none()));
        assert!(op_snap.can_click);
        assert!(op_snap.can_end_turn);

        assert!(spec_snap.board.iter().all(|c| c.color.is_none()));
        assert!(!spec_snap.can_click);
        assert!(!spec_snap.can_end_turn);

        // Reveal black card to finish the game
        let black_idx = room
            .board
            .iter()
            .position(|c| c.color == CardColor::Black)
            .unwrap();
        let turn = room.turn;
        room.reveal_card(&blue_op_id, black_idx, turn).unwrap();

        let op_finished = room.snapshot_for(&blue_op_id);
        assert_eq!(op_finished.phase, Phase::Finished);
        assert!(op_finished.board.iter().all(|c| c.color.is_some()));
        assert!(!op_finished.can_click);
    }

    #[test]
    fn strict_click_enforcement_rejects_spymaster_off_turn_stale_turn_and_revealed() {
        let (mut room, spymaster_id, blue_op_id, red_op_id, _) = setup_two_team_playing_room();
        let blue_idx = room
            .board
            .iter()
            .position(|c| c.color == CardColor::Blue)
            .unwrap();
        let turn = room.turn;

        // Spymaster cannot click
        let err = room.reveal_card(&spymaster_id, blue_idx, turn).unwrap_err();
        assert_eq!(err.code, "spymaster_cannot_click");

        // Off-turn operative cannot click
        let err = room.reveal_card(&red_op_id, blue_idx, turn).unwrap_err();
        assert_eq!(err.code, "not_your_turn");

        // Stale turn rejected
        let err = room
            .reveal_card(&blue_op_id, blue_idx, turn + 99)
            .unwrap_err();
        assert_eq!(err.code, "stale_turn");

        // Valid click reveals card
        room.reveal_card(&blue_op_id, blue_idx, turn).unwrap();

        // Clicking an already revealed card fails
        let err = room.reveal_card(&blue_op_id, blue_idx, turn).unwrap_err();
        assert_eq!(err.code, "already_revealed");
    }

    #[test]
    fn spymaster_cannot_switch_to_operative_mid_round_even_via_spectator() {
        let (mut room, spymaster_id, blue_op_id, _, _) = setup_two_team_playing_room();

        // Direct switch rejected
        let err = room
            .set_assignment(&spymaster_id, Some(Team::Blue), Role::Operative)
            .unwrap_err();
        assert_eq!(err.code, "spymaster_locked");

        // Going to spectator and trying to become operative still rejected
        room.set_assignment(&spymaster_id, None, Role::Operative)
            .unwrap();
        let err = room
            .set_assignment(&spymaster_id, Some(Team::Red), Role::Operative)
            .unwrap_err();
        assert_eq!(err.code, "spymaster_locked");

        // Operative upgrading to Spymaster mid-round locks them out of Operative for this round
        room.set_assignment(&blue_op_id, Some(Team::Blue), Role::Spymaster)
            .unwrap();
        let err = room
            .set_assignment(&blue_op_id, Some(Team::Blue), Role::Operative)
            .unwrap_err();
        assert_eq!(err.code, "spymaster_locked");
    }

    #[test]
    fn two_team_black_card_gives_immediate_win_to_opponent() {
        let (mut room, _, blue_op_id, _, _) = setup_two_team_playing_room();
        let black_idx = room
            .board
            .iter()
            .position(|c| c.color == CardColor::Black)
            .unwrap();
        let turn = room.turn;

        room.reveal_card(&blue_op_id, black_idx, turn).unwrap();

        assert_eq!(room.phase, Phase::Finished);
        assert_eq!(room.winner, Some(Team::Red));
        assert_eq!(room.win_reason, Some(WinReason::OpponentsEliminated));
        assert_eq!(room.eliminated_teams, vec![Team::Blue]);
        assert_eq!(room.active_team, None);
    }

    #[test]
    fn three_team_black_card_eliminates_one_team_and_eliminated_team_cannot_win_later() {
        let (mut room, blue_id, red_id, green_id) = setup_three_team_playing_room();

        // Blue clicks Black -> Blue is eliminated, Red & Green keep playing!
        let black_idx = room
            .board
            .iter()
            .position(|c| c.color == CardColor::Black)
            .unwrap();
        let turn = room.turn;
        room.reveal_card(&blue_id, black_idx, turn).unwrap();

        assert_eq!(room.phase, Phase::Playing);
        assert_eq!(room.winner, None);
        assert_eq!(room.eliminated_teams, vec![Team::Blue]);
        assert_eq!(room.active_team, Some(Team::Red));

        // Reveal all Blue cards while Red & Green alternate turns: Blue MUST NOT win!
        let blue_indices: Vec<usize> = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Blue)
            .map(|c| c.index)
            .collect();

        for idx in blue_indices {
            let active = room.active_team.unwrap();
            let actor = if active == Team::Red {
                &red_id
            } else {
                &green_id
            };
            let t = room.turn;
            room.reveal_card(actor, idx, t).unwrap();
            assert_eq!(
                room.phase,
                Phase::Playing,
                "Eliminated team Blue must not win when its last word is revealed"
            );
            assert_eq!(room.winner, None);
            assert_ne!(room.active_team, Some(Team::Blue));
        }

        // Now let the currently active team reveal all of Red's words to trigger AllWordsFound for Red
        let red_indices: Vec<usize> = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Red)
            .map(|c| c.index)
            .collect();
        for idx in red_indices {
            if room.phase == Phase::Finished {
                break;
            }
            let active = room.active_team.unwrap();
            let actor = if active == Team::Red {
                &red_id
            } else {
                &green_id
            };
            let t = room.turn;
            room.reveal_card(actor, idx, t).unwrap();
        }

        assert_eq!(room.phase, Phase::Finished);
        assert_eq!(room.winner, Some(Team::Red));
        assert_eq!(room.win_reason, Some(WinReason::AllWordsFound));
    }

    #[test]
    fn reconnect_preserves_team_role_and_host_while_explicit_leave_transfers_host() {
        let (mut room, host) =
            Room::new("HOST1".into(), "Värd", 2, test_pool()).expect("create room");
        let guest = room.join_or_reconnect("Gäst", None);

        room.set_assignment(&host.player_id, Some(Team::Blue), Role::Spymaster)
            .unwrap();

        // Disconnect preserves host status and marks empty_since only when all disconnected
        room.disconnect_player(&host.player_id);
        assert!(room.empty_since.is_none());
        let host_player = room.players.iter().find(|p| p.id == host.player_id).unwrap();
        assert!(host_player.is_host);
        assert!(!host_player.connected);

        // Reconnect restores connection, team, role, and host status
        let reconnected = room.join_or_reconnect("", Some(&host.player_token));
        assert!(reconnected.reconnected);
        assert_eq!(reconnected.player_id, host.player_id);
        let host_player = room.players.iter().find(|p| p.id == host.player_id).unwrap();
        assert!(host_player.connected);
        assert!(host_player.is_host);
        assert_eq!(host_player.team, Some(Team::Blue));
        assert_eq!(host_player.role, Role::Spymaster);

        // Explicit leave transfers host to remaining connected player
        room.leave_player(&host.player_id);
        let guest_player = room
            .players
            .iter()
            .find(|p| p.id == guest.player_id)
            .unwrap();
        assert!(guest_player.is_host);
    }

    #[test]
    fn changing_team_count_from_3_to_2_unassigns_green_players() {
        let (mut room, host) =
            Room::new("TEAM3".into(), "Host", 3, test_pool()).expect("create room");
        let p2 = room.join_or_reconnect("Grön", None);

        room.set_assignment(&p2.player_id, Some(Team::Green), Role::Spymaster)
            .unwrap();
        room.set_team_count(&host.player_id, 2).unwrap();

        let p2_state = room.players.iter().find(|p| p.id == p2.player_id).unwrap();
        assert_eq!(p2_state.team, None);
        assert_eq!(p2_state.role, Role::Operative);
    }

    #[test]
    fn start_game_validates_every_active_team_has_operative() {
        let (mut room, host) =
            Room::new("START".into(), "Host", 2, test_pool()).expect("create room");
        room.set_assignment(&host.player_id, Some(Team::Blue), Role::Operative)
            .unwrap();

        let err = room.start_game(&host.player_id).unwrap_err();
        assert_eq!(err.code, "missing_operative");
        assert!(err.message.contains("Rött lag"));
    }

    #[test]
    fn word_deck_avoids_immediate_repeats_across_consecutive_rounds() {
        let (mut room, host_id, _, _, _) = setup_two_team_playing_room();
        let round1_words: HashSet<String> = room.board.iter().map(|c| c.word.clone()).collect();

        room.return_to_lobby(&host_id).unwrap();
        room.start_game(&host_id).unwrap();
        let round2_words: HashSet<String> = room.board.iter().map(|c| c.word.clone()).collect();

        assert_eq!(round1_words.len(), 25);
        assert_eq!(round2_words.len(), 25);
        assert!(
            round1_words.is_disjoint(&round2_words),
            "consecutive rounds should not repeat words while deck has enough words"
        );
    }

    #[test]
    fn dev_mode_allows_solo_start_and_free_mid_round_role_switching() {
        let (room, host) = Room::new("DEVRM".into(), "Dev", 3, test_pool()).expect("create room");
        let mut room = room.with_dev_mode(true);

        // Solo unassigned host can start directly and gets placed as Blue Operative
        room.start_game(&host.player_id).unwrap();
        let snap = room.snapshot_for(&host.player_id);
        assert!(snap.dev_mode);
        assert_eq!(snap.phase, Phase::Playing);
        assert!(snap.can_click);
        assert!(snap.board.iter().all(|c| c.color.is_none()));

        // Switch freely to Spymaster mid-round -> sees all colors, cannot click
        room.set_assignment(&host.player_id, Some(Team::Blue), Role::Spymaster)
            .unwrap();
        let spy_snap = room.snapshot_for(&host.player_id);
        assert!(!spy_snap.can_click);
        assert!(spy_snap.board.iter().all(|c| c.color.is_some()));

        // Switch back to Red Operative mid-round (normally blocked) -> allowed in dev mode
        room.set_assignment(&host.player_id, Some(Team::Red), Role::Operative)
            .unwrap();
        let red_snap = room.snapshot_for(&host.player_id);
        assert!(!red_snap.can_click); // Still Blue's turn, so server turn-lock still works!
        assert!(red_snap.board.iter().all(|c| c.color.is_none()));
    }

    #[test]
    fn room_options_normalize_sub_options_and_validate_timer() {
        let opts = RoomOptions {
            written_clues: false,
            clue_approval: true,
            clue_count_in_app: false,
            limit_guesses: true,
            turn_timer_enabled: false,
            turn_timer_secs: 0,
        };
        let (room, _) =
            Room::new_with_options("OPTS1".into(), "Host", 2, opts, test_pool()).unwrap();
        assert!(!room.options.clue_approval);
        assert!(!room.options.limit_guesses);
        assert_eq!(room.options.turn_timer_secs, DEFAULT_TURN_TIMER_SECS);

        let bad_timer = RoomOptions {
            turn_timer_enabled: true,
            turn_timer_secs: 0,
            ..Default::default()
        };
        let err =
            Room::new_with_options("OPTS2".into(), "Host", 2, bad_timer, test_pool()).unwrap_err();
        assert_eq!(err.code, "invalid_timer_duration");
    }

    #[test]
    fn written_clue_with_approval_hides_pending_clue_from_operatives_and_handles_reject_then_approve()
    {
        let opts = RoomOptions {
            written_clues: true,
            clue_approval: true,
            clue_count_in_app: true,
            limit_guesses: false,
            turn_timer_enabled: false,
            turn_timer_secs: DEFAULT_TURN_TIMER_SECS,
        };
        let (mut room, blue_spy) =
            Room::new_with_options("CLUE1".into(), "BlueSpy", 2, opts, test_pool()).unwrap();
        let blue_op = room.join_or_reconnect("BlueOp", None);
        let red_spy = room.join_or_reconnect("RedSpy", None);
        let red_op = room.join_or_reconnect("RedOp", None);

        room.set_assignment(&blue_spy.player_id, Some(Team::Blue), Role::Spymaster)
            .unwrap();
        room.set_assignment(&blue_op.player_id, Some(Team::Blue), Role::Operative)
            .unwrap();
        room.set_assignment(&red_op.player_id, Some(Team::Red), Role::Operative)
            .unwrap();

        // Missing Red Spymaster should block start when in-app clues are enabled
        let err = room.start_game(&blue_spy.player_id).unwrap_err();
        assert_eq!(err.code, "missing_spymaster");

        room.set_assignment(&red_spy.player_id, Some(Team::Red), Role::Spymaster)
            .unwrap();
        room.start_game(&blue_spy.player_id).unwrap();

        let turn = room.turn;
        assert_eq!(room.turn_phase, TurnPhase::WaitingForClue);

        // Operative cannot click before clue is given
        let err = room.reveal_card(&blue_op.player_id, 0, turn).unwrap_err();
        assert_eq!(err.code, "waiting_for_clue");

        // Active spymaster submits clue -> enters PendingApproval
        room.submit_clue(&blue_spy.player_id, Some("Djur".into()), Some(2), turn)
            .unwrap();
        assert_eq!(room.turn_phase, TurnPhase::PendingApproval);

        // Operative MUST NOT see unapproved clue word and cannot click
        let op_snap = room.snapshot_for(&blue_op.player_id);
        assert!(op_snap.clue.is_none());
        assert!(!op_snap.can_click);

        // Opposing spymaster sees pending clue word only (not word count) and can approve/reject
        let red_spy_snap = room.snapshot_for(&red_spy.player_id);
        assert!(red_spy_snap.can_approve_clue);
        assert_eq!(
            red_spy_snap.clue.as_ref().and_then(|c| c.word.as_deref()),
            Some("Djur")
        );
        assert_eq!(red_spy_snap.clue.as_ref().and_then(|c| c.count), None);

        // Active spymaster cannot approve own clue
        let err = room
            .review_clue(&blue_spy.player_id, true, turn)
            .unwrap_err();
        assert_eq!(err.code, "cannot_review_clue");

        // Opposing spymaster rejects -> returns to WaitingForClue
        room.review_clue(&red_spy.player_id, false, turn).unwrap();
        assert_eq!(room.turn_phase, TurnPhase::WaitingForClue);
        assert!(room.current_clue.is_none());

        // Active spymaster submits revised clue and opposing spymaster approves
        room.submit_clue(&blue_spy.player_id, Some("Skog".into()), Some(2), turn)
            .unwrap();
        room.review_clue(&red_spy.player_id, true, turn).unwrap();
        assert_eq!(room.turn_phase, TurnPhase::Guessing);

        let op_snap = room.snapshot_for(&blue_op.player_id);
        assert!(op_snap.can_click);
        assert_eq!(
            op_snap.clue.as_ref().and_then(|c| c.word.as_deref()),
            Some("Skog")
        );
        assert_eq!(op_snap.clue.as_ref().and_then(|c| c.count), Some(2));
    }

    #[test]
    fn three_team_clue_approval_requires_both_opposing_spymasters() {
        let opts = RoomOptions {
            written_clues: true,
            clue_approval: true,
            ..Default::default()
        };
        let (mut room, blue_spy) =
            Room::new_with_options("CLUE3".into(), "BlueSpy", 3, opts, test_pool()).unwrap();
        let blue_op = room.join_or_reconnect("BlueOp", None);
        let red_spy = room.join_or_reconnect("RedSpy", None);
        let red_op = room.join_or_reconnect("RedOp", None);
        let green_spy = room.join_or_reconnect("GreenSpy", None);
        let green_op = room.join_or_reconnect("GreenOp", None);

        room.set_assignment(&blue_spy.player_id, Some(Team::Blue), Role::Spymaster)
            .unwrap();
        room.set_assignment(&blue_op.player_id, Some(Team::Blue), Role::Operative)
            .unwrap();
        room.set_assignment(&red_spy.player_id, Some(Team::Red), Role::Spymaster)
            .unwrap();
        room.set_assignment(&red_op.player_id, Some(Team::Red), Role::Operative)
            .unwrap();
        room.set_assignment(&green_spy.player_id, Some(Team::Green), Role::Spymaster)
            .unwrap();
        room.set_assignment(&green_op.player_id, Some(Team::Green), Role::Operative)
            .unwrap();

        room.start_game(&blue_spy.player_id).unwrap();
        let turn = room.turn;

        room.submit_clue(&blue_spy.player_id, Some("Hav".into()), None, turn)
            .unwrap();
        assert_eq!(room.turn_phase, TurnPhase::PendingApproval);

        // Red approves -> still PendingApproval waiting for Green
        room.review_clue(&red_spy.player_id, true, turn).unwrap();
        assert_eq!(room.turn_phase, TurnPhase::PendingApproval);
        assert!(!room.snapshot_for(&red_spy.player_id).can_approve_clue);
        assert!(room.snapshot_for(&green_spy.player_id).can_approve_clue);

        // Green approves -> moves to Guessing
        room.review_clue(&green_spy.player_id, true, turn).unwrap();
        assert_eq!(room.turn_phase, TurnPhase::Guessing);
        assert!(room.snapshot_for(&blue_op.player_id).can_click);
    }

    #[test]
    fn limit_guesses_advances_turn_after_exact_clue_count() {
        let opts = RoomOptions {
            written_clues: false,
            clue_approval: false,
            clue_count_in_app: true,
            limit_guesses: true,
            turn_timer_enabled: false,
            turn_timer_secs: DEFAULT_TURN_TIMER_SECS,
        };
        let (mut room, blue_spy) =
            Room::new_with_options("LIMIT".into(), "BlueSpy", 2, opts, test_pool()).unwrap();
        let blue_op = room.join_or_reconnect("BlueOp", None);
        let red_spy = room.join_or_reconnect("RedSpy", None);
        let red_op = room.join_or_reconnect("RedOp", None);

        room.set_assignment(&blue_spy.player_id, Some(Team::Blue), Role::Spymaster)
            .unwrap();
        room.set_assignment(&blue_op.player_id, Some(Team::Blue), Role::Operative)
            .unwrap();
        room.set_assignment(&red_spy.player_id, Some(Team::Red), Role::Spymaster)
            .unwrap();
        room.set_assignment(&red_op.player_id, Some(Team::Red), Role::Operative)
            .unwrap();

        room.start_game(&blue_spy.player_id).unwrap();
        let turn = room.turn;

        // Submit count = 2 (no written word needed)
        room.submit_clue(&blue_spy.player_id, None, Some(2), turn)
            .unwrap();
        assert_eq!(room.turn_phase, TurnPhase::Guessing);

        let blue_indices: Vec<usize> = room
            .board
            .iter()
            .filter(|c| c.color == CardColor::Blue)
            .map(|c| c.index)
            .collect();

        // Guess 1: Blue keeps turn
        room.reveal_card(&blue_op.player_id, blue_indices[0], turn)
            .unwrap();
        assert_eq!(room.active_team, Some(Team::Blue));
        assert_eq!(room.guesses_this_turn, 1);

        // Guess 2: reaches limit (2) -> turn automatically advances to Red!
        room.reveal_card(&blue_op.player_id, blue_indices[1], turn)
            .unwrap();
        assert_eq!(room.active_team, Some(Team::Red));
        assert_eq!(room.turn, turn + 1);
        assert_eq!(room.turn_phase, TurnPhase::WaitingForClue);
        assert_eq!(room.guesses_this_turn, 0);
    }

    #[test]
    fn reconnect_reclaims_disconnected_player_by_name_and_host_can_kick_offline_only() {
        let (mut room, host) =
            Room::new("RECL".into(), "Host", 2, test_pool()).expect("create room");
        let marcus = room.join_or_reconnect("Marcus", None);
        room.set_assignment(&marcus.player_id, Some(Team::Blue), Role::Operative)
            .unwrap();

        // While Marcus is connected, host cannot kick him and another "Marcus" creates a new player
        let err = room
            .kick_player(&host.player_id, &marcus.player_id)
            .unwrap_err();
        assert_eq!(err.code, "player_still_connected");

        // Marcus disconnects
        room.disconnect_player(&marcus.player_id);

        // Marcus rejoins without token (e.g., different browser) with matching name (case-insensitive)
        let reclaimed = room.join_or_reconnect("marcus", None);
        assert!(reclaimed.reconnected);
        assert_eq!(reclaimed.player_id, marcus.player_id);
        assert_eq!(room.players.len(), 2);
        let p = room
            .players
            .iter()
            .find(|p| p.id == marcus.player_id)
            .unwrap();
        assert!(p.connected);
        assert_eq!(p.team, Some(Team::Blue));
        assert_eq!(p.role, Role::Operative);

        // Disconnect again -> host can now remove him, non-host cannot
        room.disconnect_player(&marcus.player_id);
        let ghost = room.join_or_reconnect("Ghost", None);
        room.disconnect_player(&ghost.player_id);

        let err = room
            .kick_player(&marcus.player_id, &ghost.player_id)
            .unwrap_err();
        assert_eq!(err.code, "not_host");

        room.kick_player(&host.player_id, &ghost.player_id).unwrap();
        assert!(!room.players.iter().any(|p| p.id == ghost.player_id));
    }
}

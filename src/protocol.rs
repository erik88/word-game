use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Team {
    Blue,
    Red,
    Green,
}

impl Team {
    pub fn label_sv(self) -> &'static str {
        match self {
            Team::Blue => "Blå",
            Team::Red => "Röd",
            Team::Green => "Grön",
        }
    }

    pub fn team_label_sv(self) -> &'static str {
        match self {
            Team::Blue => "Blått lag",
            Team::Red => "Rött lag",
            Team::Green => "Grönt lag",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Operative,
    Spymaster,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Lobby,
    Playing,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardColor {
    Blue,
    Red,
    Green,
    Neutral,
    Black,
}

impl CardColor {
    pub fn team(self) -> Option<Team> {
        match self {
            CardColor::Blue => Some(Team::Blue),
            CardColor::Red => Some(Team::Red),
            CardColor::Green => Some(Team::Green),
            CardColor::Neutral | CardColor::Black => None,
        }
    }

    pub fn label_sv(self) -> &'static str {
        match self {
            CardColor::Blue => "blått",
            CardColor::Red => "rött",
            CardColor::Green => "grönt",
            CardColor::Neutral => "neutralt",
            CardColor::Black => "svart",
        }
    }
}

pub const DEFAULT_TURN_TIMER_SECS: u32 = 300;
pub const MIN_TURN_TIMER_SECS: u32 = 1;
pub const MAX_TURN_TIMER_SECS: u32 = 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomOptions {
    #[serde(default)]
    pub written_clues: bool,
    #[serde(default)]
    pub clue_approval: bool,
    #[serde(default)]
    pub clue_count_in_app: bool,
    #[serde(default)]
    pub limit_guesses: bool,
    #[serde(default)]
    pub turn_timer_enabled: bool,
    #[serde(default = "default_turn_timer_secs")]
    pub turn_timer_secs: u32,
}

impl Default for RoomOptions {
    fn default() -> Self {
        Self {
            written_clues: false,
            clue_approval: false,
            clue_count_in_app: false,
            limit_guesses: false,
            turn_timer_enabled: false,
            turn_timer_secs: DEFAULT_TURN_TIMER_SECS,
        }
    }
}

impl RoomOptions {
    pub fn normalized(mut self) -> Self {
        if !self.written_clues {
            self.clue_approval = false;
        }
        if !self.clue_count_in_app {
            self.limit_guesses = false;
        }
        self
    }

    pub fn requires_in_app_clue(self) -> bool {
        self.written_clues || self.clue_count_in_app
    }
}

fn default_turn_timer_secs() -> u32 {
    DEFAULT_TURN_TIMER_SECS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnPhase {
    WaitingForClue,
    PendingApproval,
    Guessing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClueView {
    pub word: Option<String>,
    pub count: Option<u8>,
    pub submitted_by: String,
    pub approved_by_teams: Vec<Team>,
    pub required_approval_teams: Vec<Team>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WinReason {
    AllWordsFound,
    OpponentsEliminated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerView {
    pub id: String,
    pub name: String,
    pub team: Option<Team>,
    pub role: Role,
    pub connected: bool,
    pub is_host: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardView {
    pub index: usize,
    pub word: String,
    pub revealed: bool,
    /// `Some` only when the card is revealed, the round is finished, or the viewer is a Spymaster.
    pub color: Option<CardColor>,
    pub revealed_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamCounts {
    pub blue: u8,
    pub red: u8,
    pub green: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameEvent {
    pub message: String,
    pub actor: Option<String>,
    pub word: Option<String>,
    pub color: Option<CardColor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomSnapshot {
    pub room_code: String,
    pub phase: Phase,
    pub team_count: u8,
    pub round: u32,
    pub word_pool_size: usize,
    pub you_id: String,
    pub players: Vec<PlayerView>,
    pub board: Vec<CardView>,
    pub active_team: Option<Team>,
    pub turn: u32,
    pub guesses_this_turn: u32,
    pub remaining: TeamCounts,
    pub eliminated_teams: Vec<Team>,
    pub winner: Option<Team>,
    pub win_reason: Option<WinReason>,
    pub last_event: Option<GameEvent>,
    pub can_click: bool,
    pub can_end_turn: bool,
    #[serde(default)]
    pub options: RoomOptions,
    pub turn_phase: TurnPhase,
    pub clue: Option<ClueView>,
    pub can_submit_clue: bool,
    pub can_approve_clue: bool,
    pub turn_remaining_ms: Option<u64>,
    pub turn_timer_paused: bool,
    #[serde(default)]
    pub dev_mode: bool,
}

/// Messages sent from WebSocket client to server.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    CreateRoom {
        name: String,
        #[serde(default = "default_team_count")]
        team_count: u8,
        #[serde(default)]
        options: RoomOptions,
    },
    JoinRoom {
        room_code: String,
        name: String,
        #[serde(default)]
        player_token: Option<String>,
    },
    SetTeamCount {
        team_count: u8,
    },
    SetRoomOptions {
        options: RoomOptions,
    },
    SetAssignment {
        team: Option<Team>,
        role: Role,
    },
    StartGame,
    SubmitClue {
        #[serde(default)]
        word: Option<String>,
        #[serde(default)]
        count: Option<u8>,
        turn: u32,
    },
    ReviewClue {
        approve: bool,
        turn: u32,
    },
    RevealCard {
        index: usize,
        turn: u32,
    },
    EndTurn {
        turn: u32,
    },
    ForceEndTurn,
    KickPlayer {
        player_id: String,
    },
    ReturnToLobby,
    LeaveRoom,
    Ping,
}

fn default_team_count() -> u8 {
    2
}

/// Messages sent from WebSocket server to client.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Session {
        room_code: String,
        player_id: String,
        player_token: String,
    },
    RoomState(RoomSnapshot),
    Error {
        code: String,
        message: String,
    },
    LeftRoom,
    Pong,
}

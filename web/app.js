(() => {
  "use strict";

  // =========================================================================
  // Constants & Storage Keys
  // =========================================================================

  const STORAGE_NAME_KEY = "ordspel_name";
  const STORAGE_SESSIONS_KEY = "ordspel_sessions";

  const TEAM_META = {
    blue: {
      id: "blue",
      short: "Blå",
      noun: "Lag Blå",
      definite: "Blått lag",
      possessive: "Blått lags",
      startWords2: 9,
      startWords3: 9,
    },
    red: {
      id: "red",
      short: "Röd",
      noun: "Lag Röd",
      definite: "Rött lag",
      possessive: "Rött lags",
      startWords2: 8,
      startWords3: 8,
    },
    green: {
      id: "green",
      short: "Grön",
      noun: "Lag Grön",
      definite: "Grönt lag",
      possessive: "Grönt lags",
      startWords2: 0,
      startWords3: 7,
    },
  };

  const CARD_COLOR_META = {
    blue: { badge: "B", label: "Blått ord" },
    red: { badge: "R", label: "Rött ord" },
    green: { badge: "G", label: "Grönt ord" },
    neutral: { badge: "N", label: "Neutralt ord" },
    black: { badge: "✕", label: "Svart ord" },
  };

  const PING_INTERVAL_MS = 25000;
  const PONG_WATCHDOG_MS = 3500;
  const MAX_BACKOFF_MS = 5000;

  // =========================================================================
  // Application State
  // =========================================================================

  const state = {
    ws: null,
    connStatus: "disconnected", // "disconnected" | "connecting" | "connected" | "reconnecting"
    reconnectAttempt: 0,
    reconnectTimer: null,
    pingTimer: null,
    pongWatchdogTimer: null,
    lastMessageAt: 0,

    activeTab: "create", // "create" | "join"

    currentRoomCode: null,
    currentName: "",
    pendingIntent: null, // { type: "create" | "join", ... }
    snapshot: null,
    healthWordCount: null,

    // Board animation & double-click guards
    lastBoardRoundKey: null,
    lastClueTurnKey: null,
    lastCluePopupTurnKey: null,
    prevRevealedIndices: new Set(),
    pendingReveal: null, // { index, turn, timer }

    // Turn countdown timer
    timerDeadlineMs: null,
    timerRemainingMs: null,
    timerPaused: false,
    timerTickInterval: null,

    // Start-of-round team popup timer
    teamIntroTimer: null,
    teamIntroFadeTimer: null,

    // Clue announcement popup timers
    clueIntroTimer: null,
    clueIntroFlyTimer: null,

    // Confirm modal callback
    confirmCallback: null,
  };

  // =========================================================================
  // DOM References
  // =========================================================================

  const dom = {
    toastContainer: document.getElementById("toast-container"),
    teamIntroPopup: document.getElementById("team-intro-popup"),
    clueIntroPopup: document.getElementById("clue-intro-popup"),

    // Views
    viewLanding: document.getElementById("view-landing"),
    viewLobby: document.getElementById("view-lobby"),
    viewGame: document.getElementById("view-game"),

    // Landing
    landingReconnecting: document.getElementById("landing-reconnecting"),
    landingReconnectingText: document.getElementById("landing-reconnecting-text"),
    inputName: document.getElementById("input-name"),
    tabCreate: document.getElementById("tab-create"),
    tabJoin: document.getElementById("tab-join"),
    panelCreate: document.getElementById("panel-create"),
    panelJoin: document.getElementById("panel-join"),
    btnCreateRoom: document.getElementById("btn-create-room"),
    inputRoomCode: document.getElementById("input-room-code"),
    btnJoinRoom: document.getElementById("btn-join-room"),
    landingWordCount: document.getElementById("landing-word-count"),

    // Lobby
    lobbyRoomCode: document.getElementById("lobby-room-code"),
    lobbyConnPill: document.getElementById("lobby-conn-pill"),
    btnCopyCode: document.getElementById("btn-copy-code"),
    btnCopyLink: document.getElementById("btn-copy-link"),
    btnLobbyLeave: document.getElementById("btn-lobby-leave"),
    lobbyTeamCountHost: document.getElementById("lobby-team-count-host"),
    lobbyTeamCountBadge: document.getElementById("lobby-team-count-badge"),
    lobbyOptionsHost: document.getElementById("lobby-options-host"),
    lobbyOptionsReadonly: document.getElementById("lobby-options-readonly"),
    lobbyOptWrittenClues: document.getElementById("lobby-opt-written-clues"),
    lobbyOptClueApproval: document.getElementById("lobby-opt-clue-approval"),
    lobbyOptClueApprovalWrap: document.getElementById("lobby-opt-clue-approval-wrap"),
    lobbyOptClueCount: document.getElementById("lobby-opt-clue-count"),
    lobbyOptLimitGuesses: document.getElementById("lobby-opt-limit-guesses"),
    lobbyOptLimitGuessesWrap: document.getElementById("lobby-opt-limit-guesses-wrap"),
    lobbyOptTurnTimer: document.getElementById("lobby-opt-turn-timer"),
    lobbyOptTimerMinsWrap: document.getElementById("lobby-opt-timer-mins-wrap"),
    lobbyOptTurnTimerMins: document.getElementById("lobby-opt-turn-timer-mins"),
    lobbyTeamsGrid: document.getElementById("lobby-teams-grid"),
    lobbySpectatorCount: document.getElementById("lobby-spectator-count"),
    btnBecomeSpectator: document.getElementById("btn-become-spectator"),
    lobbySpectatorsList: document.getElementById("lobby-spectators-list"),
    lobbyStartHints: document.getElementById("lobby-start-hints"),
    btnStartGame: document.getElementById("btn-start-game"),
    lobbyWaitingHost: document.getElementById("lobby-waiting-host"),

    // Game
    btnGameCopyLink: document.getElementById("btn-game-copy-link"),
    gameRoomCode: document.getElementById("game-room-code"),
    gameCopyFeedback: document.getElementById("game-copy-feedback"),
    gameConnPill: document.getElementById("game-conn-pill"),
    gameMenuConnDot: document.getElementById("game-menu-conn-dot"),
    gameScoreboard: document.getElementById("game-scoreboard"),
    gameBarClue: document.getElementById("game-bar-clue"),
    gameTimerPill: document.getElementById("game-timer-pill"),
    clueBar: document.getElementById("clue-bar"),
    clueSubmitForm: document.getElementById("clue-submit-form"),
    inputClueWord: document.getElementById("input-clue-word"),
    clueCountWrap: document.getElementById("clue-count-wrap"),
    inputClueCount: document.getElementById("input-clue-count"),
    btnSubmitClue: document.getElementById("btn-submit-clue"),
    clueStatusArea: document.getElementById("clue-status-area"),
    btnOpenGameMenu: document.getElementById("btn-open-game-menu"),
    btnCloseGameMenu: document.getElementById("btn-close-game-menu"),
    modalGameMenu: document.getElementById("modal-game-menu"),
    btnOpenRules: document.getElementById("btn-open-rules"),
    btnGameLeave: document.getElementById("btn-game-leave"),

    turnBanner: document.getElementById("turn-banner"),
    turnBannerTitle: document.getElementById("turn-banner-title"),
    turnBannerActions: document.getElementById("turn-banner-actions"),

    lastEventBar: document.getElementById("last-event-bar"),
    lastEventSwatch: document.getElementById("last-event-swatch"),
    lastEventText: document.getElementById("last-event-text"),

    board: document.getElementById("board"),
    btnDevToggle: document.getElementById("btn-dev-toggle"),
    btnDevClose: document.getElementById("btn-dev-close"),
    devBar: document.getElementById("dev-bar"),
    devBarButtons: document.getElementById("dev-bar-buttons"),

    drawerTeams: document.getElementById("drawer-teams"),
    drawerRoleActions: document.getElementById("drawer-role-actions"),
    drawerHostControls: document.getElementById("drawer-host-controls"),
    btnForceEndTurn: document.getElementById("btn-force-end-turn"),
    btnReturnLobby: document.getElementById("btn-return-lobby"),

    // Modals
    modalRules: document.getElementById("modal-rules"),
    btnCloseRules: document.getElementById("btn-close-rules"),
    btnCloseRulesOk: document.getElementById("btn-close-rules-ok"),
    modalWordCount: document.getElementById("modal-word-count"),

    modalConfirm: document.getElementById("modal-confirm"),
    modalConfirmTitle: document.getElementById("modal-confirm-title"),
    modalConfirmMessage: document.getElementById("modal-confirm-message"),
    btnConfirmClose: document.getElementById("btn-confirm-close"),
    btnConfirmCancel: document.getElementById("btn-confirm-cancel"),
    btnConfirmOk: document.getElementById("btn-confirm-ok"),
  };

  // =========================================================================
  // Safe Storage Helpers
  // =========================================================================

  function getSavedName() {
    try {
      return (localStorage.getItem(STORAGE_NAME_KEY) || "").trim();
    } catch {
      return "";
    }
  }

  function saveName(name) {
    try {
      localStorage.setItem(STORAGE_NAME_KEY, name);
    } catch {
      // Ignore storage errors (private mode / quota)
    }
  }

  function getSessionsMap() {
    try {
      const raw = localStorage.getItem(STORAGE_SESSIONS_KEY);
      if (!raw) return {};
      const parsed = JSON.parse(raw);
      return parsed && typeof parsed === "object" ? parsed : {};
    } catch {
      return {};
    }
  }

  function getRoomSession(roomCode) {
    if (!roomCode) return null;
    const map = getSessionsMap();
    const entry = map[roomCode.toUpperCase()];
    if (entry && typeof entry.playerToken === "string" && entry.playerToken.length > 0) {
      return entry;
    }
    return null;
  }

  function saveRoomSession(roomCode, { playerToken, playerId, name }) {
    if (!roomCode) return;
    const code = roomCode.toUpperCase();
    try {
      const map = getSessionsMap();
      map[code] = { playerToken, playerId, name };
      localStorage.setItem(STORAGE_SESSIONS_KEY, JSON.stringify(map));
    } catch {
      // Ignore storage errors
    }
  }

  function removeRoomSession(roomCode) {
    if (!roomCode) return;
    const code = roomCode.toUpperCase();
    try {
      const map = getSessionsMap();
      if (Object.prototype.hasOwnProperty.call(map, code)) {
        delete map[code];
        localStorage.setItem(STORAGE_SESSIONS_KEY, JSON.stringify(map));
      }
    } catch {
      // Ignore storage errors
    }
  }

  // =========================================================================
  // DOM & Utility Helpers (XSS-safe: always uses textContent)
  // =========================================================================

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  }

  function normalizeRoomCode(raw) {
    return String(raw || "")
      .toUpperCase()
      .replace(/[^A-Z0-9]/g, "")
      .slice(0, 4);
  }

  function getUrlRoomCode() {
    const pathMatch = window.location.pathname.match(/^\/room\/([A-Za-z0-9]{4,8})\/?$/);
    if (pathMatch) {
      return normalizeRoomCode(pathMatch[1]);
    }
    const params = new URLSearchParams(window.location.search);
    const paramCode = params.get("room");
    if (paramCode) {
      return normalizeRoomCode(paramCode);
    }
    return null;
  }

  function setBrowserUrl(path) {
    try {
      if (window.location.pathname + window.location.search !== path) {
        window.history.replaceState(null, "", path);
      }
    } catch {
      // Ignore history API errors
    }
  }

  function getActiveTeams(teamCount) {
    return teamCount === 3 ? ["blue", "red", "green"] : ["blue", "red"];
  }

  function getYou(snapshot) {
    if (!snapshot || !Array.isArray(snapshot.players)) return null;
    return snapshot.players.find((p) => p.id === snapshot.you_id) || null;
  }

  function showToast(message, kind = "error", durationMs = 3800) {
    if (!message) return;
    const toast = el("div", `toast toast-${kind}`);
    toast.setAttribute("role", "status");
    toast.appendChild(el("span", "", message));
    dom.toastContainer.appendChild(toast);

    window.setTimeout(() => {
      toast.classList.add("is-leaving");
      window.setTimeout(() => {
        toast.remove();
      }, 200);
    }, durationMs);
  }

  async function copyToClipboard(text) {
    if (navigator.clipboard && window.isSecureContext) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        // Fallback below
      }
    }
    try {
      const textarea = document.createElement("textarea");
      textarea.value = text;
      textarea.setAttribute("readonly", "");
      textarea.style.position = "fixed";
      textarea.style.top = "-9999px";
      textarea.style.left = "-9999px";
      document.body.appendChild(textarea);
      textarea.select();
      const ok = document.execCommand("copy");
      textarea.remove();
      return ok;
    } catch {
      return false;
    }
  }

  function flashButtonLabel(button, copiedText, originalText) {
    if (button._flashTimer) {
      clearTimeout(button._flashTimer);
    }
    button.textContent = copiedText;
    button._flashTimer = window.setTimeout(() => {
      button.textContent = originalText;
      button._flashTimer = null;
    }, 1800);
  }

  // =========================================================================
  // Health Endpoint (Word Pool Count)
  // =========================================================================

  async function fetchHealth() {
    try {
      const res = await fetch("/api/health", { cache: "no-store" });
      if (!res.ok) throw new Error("health failed");
      const data = await res.json();
      if (typeof data.words === "number") {
        state.healthWordCount = data.words;
        updateWordCountDisplays();
      }
    } catch {
      dom.landingWordCount.textContent = "Svensk ordlista redo för spel.";
    }
  }

  function renderWordCountLine(target, count, openInNewTab) {
    target.replaceChildren();
    target.appendChild(document.createTextNode("Det finns för närvarande "));
    const link = document.createElement("a");
    link.href = "/words";
    link.className = "words-link";
    link.textContent = `${count} ord`;
    if (openInNewTab) {
      link.target = "_blank";
      link.rel = "noopener";
    }
    target.appendChild(link);
    target.appendChild(document.createTextNode(" inlagda i ordlistan."));
  }

  function updateWordCountDisplays() {
    const count =
      (state.snapshot && typeof state.snapshot.word_pool_size === "number"
        ? state.snapshot.word_pool_size
        : state.healthWordCount);
    if (typeof count === "number") {
      renderWordCountLine(dom.landingWordCount, count, false);
      renderWordCountLine(dom.modalWordCount, count, true);
    }
  }

  // =========================================================================
  // WebSocket Connection, Reconnect & Liveness
  // =========================================================================

  function getWsUrl() {
    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    return `${proto}//${window.location.host}/ws`;
  }

  function setConnStatus(status) {
    state.connStatus = status;
    const pills = [dom.lobbyConnPill, dom.gameConnPill];
    const config = {
      connected: { cls: "conn-connected", text: "Ansluten" },
      connecting: { cls: "conn-reconnecting", text: "Ansluter..." },
      reconnecting: { cls: "conn-reconnecting", text: "Återansluter..." },
      disconnected: { cls: "conn-disconnected", text: "Frånkopplad" },
    }[status] || { cls: "conn-disconnected", text: "Frånkopplad" };

    for (const pill of pills) {
      pill.classList.remove("conn-connected", "conn-reconnecting", "conn-disconnected");
      pill.classList.add(config.cls);
      const textEl = pill.querySelector(".conn-text");
      if (textEl) textEl.textContent = config.text;
    }

    if (dom.gameMenuConnDot) {
      dom.gameMenuConnDot.classList.remove("conn-connected", "conn-reconnecting", "conn-disconnected");
      dom.gameMenuConnDot.classList.add(config.cls);
    }
  }

  function clearTimers() {
    if (state.pingTimer) {
      clearInterval(state.pingTimer);
      state.pingTimer = null;
    }
    if (state.pongWatchdogTimer) {
      clearTimeout(state.pongWatchdogTimer);
      state.pongWatchdogTimer = null;
    }
  }

  function clearReconnectTimer() {
    if (state.reconnectTimer) {
      clearTimeout(state.reconnectTimer);
      state.reconnectTimer = null;
    }
  }

  function closeWebSocket() {
    clearReconnectTimer();
    clearTimers();
    if (state.ws) {
      const ws = state.ws;
      state.ws = null;
      try {
        ws.close();
      } catch {
        // ignore close errors
      }
    }
    setConnStatus("disconnected");
  }

  function sendWs(payload) {
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      state.ws.send(JSON.stringify(payload));
      return true;
    }
    return false;
  }

  function sendPendingOrReconnect() {
    if (state.pendingIntent) {
      const intent = state.pendingIntent;
      if (intent.type === "create") {
        sendWs({
          type: "create_room",
          name: intent.name,
          team_count: intent.team_count,
        });
      } else if (intent.type === "join") {
        sendWs({
          type: "join_room",
          room_code: intent.room_code,
          name: intent.name,
          player_token: intent.player_token || null,
        });
      }
      return;
    }

    if (state.currentRoomCode) {
      const saved = getRoomSession(state.currentRoomCode);
      sendWs({
        type: "join_room",
        room_code: state.currentRoomCode,
        name: (saved && saved.name) || state.currentName || getSavedName() || "Spelare",
        player_token: saved ? saved.playerToken : null,
      });
    }
  }

  function connectWebSocket(isRetry = false) {
    clearReconnectTimer();

    if (state.ws && (state.ws.readyState === WebSocket.OPEN || state.ws.readyState === WebSocket.CONNECTING)) {
      if (state.ws.readyState === WebSocket.OPEN) {
        sendPendingOrReconnect();
      }
      return;
    }

    setConnStatus(isRetry ? "reconnecting" : "connecting");

    let ws;
    try {
      ws = new WebSocket(getWsUrl());
    } catch {
      scheduleReconnect();
      return;
    }

    state.ws = ws;

    ws.addEventListener("open", () => {
      if (state.ws !== ws) return;
      state.reconnectAttempt = 0;
      state.lastMessageAt = Date.now();
      setConnStatus("connected");

      clearTimers();
      state.pingTimer = window.setInterval(() => {
        if (state.ws === ws && ws.readyState === WebSocket.OPEN) {
          sendWs({ type: "ping" });
        }
      }, PING_INTERVAL_MS);

      sendPendingOrReconnect();
    });

    ws.addEventListener("message", (event) => {
      if (state.ws !== ws) return;
      state.lastMessageAt = Date.now();
      if (state.pongWatchdogTimer) {
        clearTimeout(state.pongWatchdogTimer);
        state.pongWatchdogTimer = null;
      }

      let msg;
      try {
        msg = JSON.parse(event.data);
      } catch {
        return;
      }
      handleServerMessage(msg);
    });

    ws.addEventListener("close", () => {
      if (state.ws !== ws) return;
      state.ws = null;
      clearTimers();

      if (state.currentRoomCode || state.pendingIntent) {
        scheduleReconnect();
      } else {
        setConnStatus("disconnected");
      }
    });

    ws.addEventListener("error", () => {
      // 'close' event follows and drives reconnection
    });
  }

  function scheduleReconnect() {
    if (!state.currentRoomCode && !state.pendingIntent) {
      setConnStatus("disconnected");
      return;
    }

    setConnStatus("reconnecting");
    clearReconnectTimer();

    const delay = Math.min(500 * Math.pow(2, state.reconnectAttempt), MAX_BACKOFF_MS);
    state.reconnectAttempt += 1;

    state.reconnectTimer = window.setTimeout(() => {
      state.reconnectTimer = null;
      connectWebSocket(true);
    }, delay);
  }

  function verifyOrReconnectOnWake() {
    if (!state.currentRoomCode && !state.pendingIntent) return;

    if (!state.ws || state.ws.readyState === WebSocket.CLOSED || state.ws.readyState === WebSocket.CLOSING) {
      state.reconnectAttempt = 0;
      connectWebSocket(true);
      return;
    }

    if (state.ws.readyState === WebSocket.OPEN) {
      // Send a Ping and ensure the server responds promptly; otherwise force reconnect.
      sendWs({ type: "ping" });
      if (state.pongWatchdogTimer) clearTimeout(state.pongWatchdogTimer);
      state.pongWatchdogTimer = window.setTimeout(() => {
        state.pongWatchdogTimer = null;
        if (state.ws) {
          try {
            state.ws.close();
          } catch {
            // ignore
          }
        }
      }, PONG_WATCHDOG_MS);
    }
  }

  // =========================================================================
  // Server Message Handling
  // =========================================================================

  function handleServerMessage(msg) {
    if (!msg || typeof msg.type !== "string") return;

    switch (msg.type) {
      case "pong":
        break;

      case "session": {
        const roomCode = normalizeRoomCode(msg.room_code);
        const nameToSave =
          (state.pendingIntent && state.pendingIntent.name) ||
          state.currentName ||
          getSavedName() ||
          "Spelare";

        state.currentRoomCode = roomCode;
        state.currentName = nameToSave;
        state.pendingIntent = null;
        setLandingBusy(false);
        dom.landingReconnecting.classList.add("hidden");

        saveRoomSession(roomCode, {
          playerToken: msg.player_token,
          playerId: msg.player_id,
          name: nameToSave,
        });

        setBrowserUrl(`/room/${roomCode}`);
        break;
      }

      case "room_state": {
        state.pendingIntent = null;
        setLandingBusy(false);
        dom.landingReconnecting.classList.add("hidden");
        clearPendingReveal();

        state.currentRoomCode = normalizeRoomCode(msg.room_code);
        state.snapshot = msg;

        // Keep saved player name fresh from server view if available
        const you = getYou(msg);
        if (you && you.name) {
          state.currentName = you.name;
          const existing = getRoomSession(state.currentRoomCode);
          if (existing && existing.name !== you.name) {
            saveRoomSession(state.currentRoomCode, { ...existing, name: you.name });
          }
        }

        setBrowserUrl(`/room/${state.currentRoomCode}`);
        updateWordCountDisplays();
        renderCurrentView();
        break;
      }

      case "left_room": {
        const oldCode = state.currentRoomCode;
        if (oldCode) {
          removeRoomSession(oldCode);
        }
        resetToLanding();
        break;
      }

      case "error": {
        clearPendingReveal();
        const errorMsg = msg.message || "Ett fel uppstod.";
        const errorCode = String(msg.code || "").toLowerCase();

        const wasPending = state.pendingIntent;
        const wasInRoom = Boolean(state.snapshot || state.currentRoomCode);

        if (wasPending) {
          state.pendingIntent = null;
          setLandingBusy(false);
          dom.landingReconnecting.classList.add("hidden");

          const isRoomMissing =
            errorCode === "room_not_found" || errorCode === "session_expired";

          if (wasPending.type === "join" && isRoomMissing) {
            removeRoomSession(wasPending.room_code);
          }

          if (wasPending.isAutoReconnect) {
            switchLandingTab("join");
            if (isRoomMissing) {
              dom.inputRoomCode.value = "";
              setBrowserUrl("/");
            } else {
              dom.inputRoomCode.value = wasPending.room_code;
            }
            dom.inputName.focus();
          }

          if (!state.currentRoomCode && !state.pendingIntent) {
            closeWebSocket();
          }
        } else if (
          wasInRoom &&
          (errorCode === "room_not_found" ||
            errorCode === "session_expired" ||
            errorCode === "not_in_room")
        ) {
          if (state.currentRoomCode && (errorCode === "room_not_found" || errorCode === "session_expired")) {
            removeRoomSession(state.currentRoomCode);
          }
          resetToLanding();
        }

        showToast(errorMsg, "error");
        break;
      }

      default:
        break;
    }
  }

  function resetToLanding() {
    clearPendingReveal();
    stopTurnTimer();
    hideTeamIntroPopup();
    hideClueIntroPopup();
    state.currentRoomCode = null;
    state.pendingIntent = null;
    state.snapshot = null;
    state.lastBoardRoundKey = null;
    state.lastClueTurnKey = null;
    state.lastCluePopupTurnKey = null;
    state.prevRevealedIndices.clear();
    closeWebSocket();
    setLandingBusy(false);
    dom.landingReconnecting.classList.add("hidden");
    closeAllModals();
    setBrowserUrl("/");
    renderCurrentView();
  }

  function clearPendingReveal() {
    if (state.pendingReveal && state.pendingReveal.timer) {
      clearTimeout(state.pendingReveal.timer);
    }
    state.pendingReveal = null;
  }

  // =========================================================================
  // View Switching & Master Render
  // =========================================================================

  function renderCurrentView() {
    const snap = state.snapshot;
    if (!snap) {
      dom.viewLanding.classList.remove("hidden");
      dom.viewLobby.classList.add("hidden");
      dom.viewGame.classList.add("hidden");
      document.title = "Ordspel — Svenskt lagspel";
      return;
    }

    dom.viewLanding.classList.add("hidden");

    if (snap.phase === "lobby") {
      stopTurnTimer();
      hideTeamIntroPopup();
      hideClueIntroPopup();
      dom.viewLobby.classList.remove("hidden");
      dom.viewGame.classList.add("hidden");
      document.title = `Rum ${snap.room_code} — Ordspel`;
      renderLobby(snap);
    } else {
      dom.viewLobby.classList.add("hidden");
      dom.viewGame.classList.remove("hidden");
      document.title = `Rum ${snap.room_code} — Ordspel`;
      renderGame(snap);
    }
  }

  // =========================================================================
  // Landing View Helpers
  // =========================================================================

  function switchLandingTab(tab) {
    state.activeTab = tab;
    const isCreate = tab === "create";

    dom.tabCreate.classList.toggle("is-active", isCreate);
    dom.tabCreate.setAttribute("aria-selected", String(isCreate));
    dom.panelCreate.classList.toggle("hidden", !isCreate);

    dom.tabJoin.classList.toggle("is-active", !isCreate);
    dom.tabJoin.setAttribute("aria-selected", String(!isCreate));
    dom.panelJoin.classList.toggle("hidden", isCreate);
  }

  function setLandingBusy(busy) {
    dom.btnCreateRoom.disabled = busy;
    dom.btnJoinRoom.disabled = busy;
    dom.btnCreateRoom.textContent = busy && state.activeTab === "create" ? "Skapar rum..." : "Skapa nytt rum";
    dom.btnJoinRoom.textContent = busy && state.activeTab === "join" ? "Ansluter..." : "Gå med";
  }

  function submitCreateRoom(evt) {
    if (evt) evt.preventDefault();
    const name = dom.inputName.value.trim();
    if (!name) {
      showToast("Skriv in ditt namn först.", "error");
      dom.inputName.focus();
      return;
    }

    saveName(name);
    state.currentName = name;
    state.pendingIntent = {
      type: "create",
      name,
      team_count: 2,
    };
    setLandingBusy(true);
    connectWebSocket(false);
  }

  function submitJoinRoom(evt) {
    if (evt) evt.preventDefault();
    const name = dom.inputName.value.trim();
    if (!name) {
      showToast("Skriv in ditt namn först.", "error");
      dom.inputName.focus();
      return;
    }

    const code = normalizeRoomCode(dom.inputRoomCode.value);
    dom.inputRoomCode.value = code;
    if (code.length < 4) {
      showToast("Ange en rumskod med 4 tecken.", "error");
      dom.inputRoomCode.focus();
      return;
    }

    saveName(name);
    state.currentName = name;
    const saved = getRoomSession(code);
    state.pendingIntent = {
      type: "join",
      room_code: code,
      name,
      player_token: saved ? saved.playerToken : null,
      isAutoReconnect: false,
    };
    setLandingBusy(true);
    connectWebSocket(false);
  }

  // =========================================================================
  // Lobby Rendering
  // =========================================================================

  function renderLobby(snap) {
    const you = getYou(snap);
    const isHost = Boolean(you && you.is_host);
    const teams = getActiveTeams(snap.team_count);

    dom.lobbyRoomCode.textContent = snap.room_code;

    // Host 2/3 teams toggle vs read-only badge
    if (isHost) {
      dom.lobbyTeamCountHost.classList.remove("hidden");
      dom.lobbyTeamCountBadge.classList.add("hidden");
      const btns = dom.lobbyTeamCountHost.querySelectorAll("[data-set-team-count]");
      btns.forEach((btn) => {
        const val = Number(btn.dataset.setTeamCount);
        btn.classList.toggle("is-active", val === snap.team_count);
        btn.setAttribute("aria-pressed", String(val === snap.team_count));
      });
    } else {
      dom.lobbyTeamCountHost.classList.add("hidden");
      dom.lobbyTeamCountBadge.classList.remove("hidden");
      dom.lobbyTeamCountBadge.textContent = `${snap.team_count} lag`;
    }

    renderLobbyOptions(snap, isHost);

    // Team columns
    dom.lobbyTeamsGrid.className = `teams-grid teams-${snap.team_count}`;
    dom.lobbyTeamsGrid.replaceChildren();

    const missingOperatives = [];
    const missingSpymasters = [];

    for (const teamId of teams) {
      const meta = TEAM_META[teamId];
      const teamPlayers = snap.players.filter((p) => p.team === teamId);
      const spymasters = teamPlayers.filter((p) => p.role === "spymaster");
      const operatives = teamPlayers.filter((p) => p.role === "operative");

      if (operatives.length === 0) missingOperatives.push(meta.noun);
      if (spymasters.length === 0) missingSpymasters.push(meta.noun);

      const card = el("article", `team-card team-${teamId}`);

      // Header
      const header = el("div", "team-card-header");
      const title = el("h2", "team-card-title");
      title.appendChild(el("span", `dot dot-${teamId}`));
      title.appendChild(document.createTextNode(meta.noun));
      header.appendChild(title);

      const wordCount = snap.team_count === 3 ? meta.startWords3 : meta.startWords2;
      header.appendChild(el("span", "team-word-pill", `${wordCount} ord`));
      card.appendChild(header);

      // Body
      const body = el("div", "team-card-body");
      const isMySpymaster = Boolean(you && you.team === teamId && you.role === "spymaster");
      const isMyOperative = Boolean(you && you.team === teamId && you.role === "operative");

      body.appendChild(
        buildRoleSection(
          "Lagledare",
          spymasters,
          snap.you_id,
          "Ingen lagledare ännu",
          isMySpymaster,
          isHost,
          () => sendWs({ type: "set_assignment", team: teamId, role: "spymaster" })
        )
      );
      body.appendChild(
        buildRoleSection(
          "Spelare",
          operatives,
          snap.you_id,
          "Inga spelare ännu",
          isMyOperative,
          isHost,
          () => sendWs({ type: "set_assignment", team: teamId, role: "operative" })
        )
      );
      card.appendChild(body);

      dom.lobbyTeamsGrid.appendChild(card);
    }

    // Spectators / Unassigned
    const spectators = snap.players.filter((p) => p.team === null);
    dom.lobbySpectatorCount.textContent = String(spectators.length);

    const isSpectator = Boolean(you && you.team === null);
    dom.btnBecomeSpectator.disabled = isSpectator;
    dom.btnBecomeSpectator.textContent = isSpectator ? "✓ Du är åskådare" : "Bli åskådare";

    dom.lobbySpectatorsList.replaceChildren();
    if (spectators.length === 0) {
      dom.lobbySpectatorsList.appendChild(el("span", "empty-slot", "Alla har valt lag."));
    } else {
      for (const p of spectators) {
        const chip = el("span", `spectator-chip${p.connected ? "" : " is-offline"}`);
        chip.appendChild(el("span", `dot ${p.connected ? "dot-online" : "dot-offline"}`));
        chip.appendChild(el("span", "", p.name));
        if (p.id === snap.you_id) chip.appendChild(el("span", "you-tag", "(du)"));
        if (p.is_host) chip.appendChild(el("span", "badge badge-host", "👑 Värd"));
        if (isHost && !p.connected && p.id !== snap.you_id) {
          chip.appendChild(buildKickOfflineButton(p));
        }
        dom.lobbySpectatorsList.appendChild(chip);
      }
    }

    // Start hints & Start button
    const opts = snap.options || {};
    const requiresSpymasters = Boolean(opts.written_clues || opts.clue_count_in_app);
    dom.lobbyStartHints.replaceChildren();
    if (snap.dev_mode) {
      dom.lobbyStartHints.appendChild(
        el(
          "div",
          "hint-soft",
          "DEV-läge: du kan starta spelet ensam och växla lag/roll fritt under omgången."
        )
      );
    } else {
      if (missingOperatives.length > 0) {
        dom.lobbyStartHints.appendChild(
          el(
            "div",
            "hint-blocking",
            `Varje lag behöver minst en spelare innan spelet kan starta (saknas i ${missingOperatives.join(", ")}).`
          )
        );
      }
      if (missingSpymasters.length > 0) {
        if (requiresSpymasters) {
          dom.lobbyStartHints.appendChild(
            el(
              "div",
              "hint-blocking",
              `Varje lag behöver minst en lagledare när ledtrådar ges i appen (saknas i ${missingSpymasters.join(", ")}).`
            )
          );
        } else {
          dom.lobbyStartHints.appendChild(
            el(
              "div",
              "hint-soft",
              `Tips: ${missingSpymasters.join(", ")} saknar lagledare — ni kan ändå starta och utse lagledare senare.`
            )
          );
        }
      }
      if (missingOperatives.length === 0 && missingSpymasters.length === 0) {
        dom.lobbyStartHints.appendChild(el("div", "hint-ready", "Alla lag är redo! Klar att börja."));
      }
    }

    const startBlocked =
      !snap.dev_mode &&
      (missingOperatives.length > 0 || (requiresSpymasters && missingSpymasters.length > 0));

    if (isHost) {
      dom.btnStartGame.classList.remove("hidden");
      dom.lobbyWaitingHost.classList.add("hidden");
      dom.btnStartGame.disabled = startBlocked;
    } else {
      dom.btnStartGame.classList.add("hidden");
      dom.lobbyWaitingHost.classList.remove("hidden");
    }
  }

  function renderLobbyOptions(snap, isHost) {
    const opts = snap.options || {};
    const timerMins = Math.max(1, Math.round((opts.turn_timer_secs || 300) / 60));

    if (isHost) {
      dom.lobbyOptionsHost.classList.remove("hidden");
      dom.lobbyOptionsReadonly.classList.add("hidden");

      dom.lobbyOptWrittenClues.checked = Boolean(opts.written_clues);
      dom.lobbyOptClueApproval.checked = Boolean(opts.written_clues && opts.clue_approval);
      dom.lobbyOptClueApproval.disabled = !opts.written_clues;
      dom.lobbyOptClueApprovalWrap.classList.toggle("is-disabled", !opts.written_clues);

      dom.lobbyOptClueCount.checked = Boolean(opts.clue_count_in_app);
      dom.lobbyOptLimitGuesses.checked = Boolean(opts.clue_count_in_app && opts.limit_guesses);
      dom.lobbyOptLimitGuesses.disabled = !opts.clue_count_in_app;
      dom.lobbyOptLimitGuessesWrap.classList.toggle("is-disabled", !opts.clue_count_in_app);

      dom.lobbyOptTurnTimer.checked = Boolean(opts.turn_timer_enabled);
      dom.lobbyOptTurnTimerMins.disabled = !opts.turn_timer_enabled;
      dom.lobbyOptTimerMinsWrap.classList.toggle("is-disabled", !opts.turn_timer_enabled);
      if (document.activeElement !== dom.lobbyOptTurnTimerMins) {
        dom.lobbyOptTurnTimerMins.value = String(timerMins);
      }
    } else {
      dom.lobbyOptionsHost.classList.add("hidden");
      dom.lobbyOptionsReadonly.classList.remove("hidden");
      dom.lobbyOptionsReadonly.replaceChildren();

      const badges = [];
      if (opts.written_clues) {
        badges.push(opts.clue_approval ? "Skriven ledtråd (godkännande)" : "Skriven ledtråd");
      }
      if (opts.clue_count_in_app) {
        badges.push(opts.limit_guesses ? "Antal ord i appen (max gissningar)" : "Antal ord i appen");
      }
      if (opts.turn_timer_enabled) {
        badges.push(`Timer ${timerMins} min`);
      }

      if (badges.length === 0) {
        dom.lobbyOptionsReadonly.appendChild(
          el("span", "muted-text", "Standardregler (muntlig ledtråd, ingen timer)")
        );
      } else {
        for (const text of badges) {
          dom.lobbyOptionsReadonly.appendChild(el("span", "badge badge-soft", text));
        }
      }
    }
  }

  function sendLobbyOptionsUpdate() {
    const rawMins = Number.parseInt(dom.lobbyOptTurnTimerMins.value, 10);
    const mins = Number.isFinite(rawMins) ? Math.min(60, Math.max(1, rawMins)) : 5;
    const written_clues = dom.lobbyOptWrittenClues.checked;
    const clue_count_in_app = dom.lobbyOptClueCount.checked;
    sendWs({
      type: "set_room_options",
      options: {
        written_clues,
        clue_approval: written_clues && dom.lobbyOptClueApproval.checked,
        clue_count_in_app,
        limit_guesses: clue_count_in_app && dom.lobbyOptLimitGuesses.checked,
        turn_timer_enabled: dom.lobbyOptTurnTimer.checked,
        turn_timer_secs: mins * 60,
      },
    });
  }

  function buildKickOfflineButton(player) {
    const btn = el("button", "btn-kick-offline", "✕");
    btn.type = "button";
    btn.title = `Ta bort frånkopplade ${player.name}`;
    btn.setAttribute("aria-label", `Ta bort frånkopplade ${player.name}`);
    btn.addEventListener("click", (evt) => {
      evt.stopPropagation();
      sendWs({ type: "kick_player", player_id: player.id });
    });
    return btn;
  }

  function buildRoleSection(title, players, youId, emptyLabel, isCurrent, isHost, onJoin) {
    const section = el("div", "role-section");
    const headingBtn = el("button", `role-heading-btn${isCurrent ? " is-current" : ""}`);
    headingBtn.type = "button";
    headingBtn.disabled = isCurrent;
    headingBtn.title = isCurrent ? `Du är ${title.toLowerCase()} i detta lag` : `Klicka för att bli ${title.toLowerCase()}`;
    headingBtn.appendChild(el("span", "role-heading-title", title));
    headingBtn.appendChild(
      el("span", "role-heading-action", isCurrent ? "✓ Vald" : "+ Gå med")
    );
    if (!isCurrent && typeof onJoin === "function") {
      headingBtn.addEventListener("click", onJoin);
    }
    section.appendChild(headingBtn);

    if (players.length === 0) {
      section.appendChild(el("div", "empty-slot", emptyLabel));
      return section;
    }

    const ul = el("ul", "player-list");
    for (const p of players) {
      const isYou = p.id === youId;
      const li = el(
        "li",
        `player-row${isYou ? " is-you" : ""}${p.connected ? "" : " is-offline"}`
      );
      li.title = p.connected ? "Ansluten" : "Frånkopplad";

      li.appendChild(el("span", `dot ${p.connected ? "dot-online" : "dot-offline"}`));
      li.appendChild(el("span", "player-name", p.name));
      if (isYou) li.appendChild(el("span", "you-tag", "(du)"));
      if (p.is_host) li.appendChild(el("span", "badge badge-host", "👑 Värd"));
      if (isHost && !p.connected && !isYou) {
        li.appendChild(buildKickOfflineButton(p));
      }

      ul.appendChild(li);
    }
    section.appendChild(ul);
    return section;
  }

  // =========================================================================
  // Game View Rendering
  // =========================================================================

  function renderGame(snap) {
    const you = getYou(snap);
    const isHost = Boolean(you && you.is_host);
    const isSpymaster = Boolean(you && you.role === "spymaster");
    const isFinished = snap.phase === "finished";
    const teams = getActiveTeams(snap.team_count);

    // Track round changes so only newly flipped cards animate
    const roundKey = `${snap.room_code}:${snap.round}`;
    const isNewRound = state.lastBoardRoundKey !== roundKey;
    if (isNewRound) {
      state.lastBoardRoundKey = roundKey;
      state.prevRevealedIndices = new Set(
        snap.board.filter((c) => c.revealed).map((c) => c.index)
      );
      if (!isFinished && you && you.team) {
        showTeamIntroPopup(snap, you);
      }
    }
    if (isFinished) {
      hideTeamIntroPopup();
      hideClueIntroPopup();
    }

    // Game-wide "your action" highlight (0px layout impact)
    const yourAction = !isFinished && Boolean(snap.can_click || snap.can_submit_clue || snap.can_approve_clue);
    const actionTheme = snap.can_approve_clue ? "approval" : (snap.active_team || "neutral");
    dom.viewGame.classList.toggle("is-your-action", yourAction);
    dom.viewGame.classList.remove("action-blue", "action-red", "action-green", "action-approval", "action-neutral");
    if (yourAction) {
      dom.viewGame.classList.add(`action-${actionTheme}`);
    }

    // Topbar room code
    dom.gameRoomCode.textContent = snap.room_code;

    // Scoreboard chips
    renderScoreboard(snap, teams);

    // Turn timer
    syncTurnTimer(snap);

    // Turn / Winner banner
    renderTurnBanner(snap, you, isHost, isSpymaster, isFinished);

    // Clue / Approval bar
    renderClueBar(snap, you, isFinished);

    // Last Event Strip (inside Game Menu overlay)
    if (snap.last_event && snap.last_event.message) {
      dom.lastEventBar.classList.remove("hidden");
      dom.lastEventText.textContent = snap.last_event.message;
      if (snap.last_event.color) {
        dom.lastEventSwatch.className = `event-swatch color-${snap.last_event.color}`;
      } else {
        dom.lastEventSwatch.className = "event-swatch hidden";
      }
    } else {
      dom.lastEventBar.classList.add("hidden");
    }

    // 5×5 Word Grid
    renderBoard(snap, isSpymaster, isFinished, isNewRound);

    // Dev-only quick switcher popover
    renderDevBar(snap, you, teams);

    // Game Menu Overlay content (Players, Roles, Host controls)
    renderGameDrawer(snap, you, isHost, isFinished, teams);
  }

  function hideTeamIntroPopup() {
    if (state.teamIntroTimer) {
      clearTimeout(state.teamIntroTimer);
      state.teamIntroTimer = null;
    }
    if (state.teamIntroFadeTimer) {
      clearTimeout(state.teamIntroFadeTimer);
      state.teamIntroFadeTimer = null;
    }
    if (dom.teamIntroPopup) {
      dom.teamIntroPopup.classList.add("hidden");
      dom.teamIntroPopup.classList.remove("is-leaving", "team-blue", "team-red", "team-green");
      dom.teamIntroPopup.replaceChildren();
    }
  }

  function showTeamIntroPopup(snap, you) {
    hideTeamIntroPopup();
    if (!dom.teamIntroPopup || !you || !you.team) return;

    const teamId = you.team;
    const meta = TEAM_META[teamId];
    if (!meta) return;

    const teammates = snap.players.filter((p) => p.team === teamId);
    const spymasters = teammates.filter((p) => p.role === "spymaster");
    const operatives = teammates.filter((p) => p.role === "operative");

    dom.teamIntroPopup.className = `team-intro-popup team-${teamId}`;
    dom.teamIntroPopup.title = "Klicka för att stänga";

    const body = el("div", "team-intro-body");

    const header = el("div", "team-intro-header");
    const title = el("h3", "team-intro-title");
    title.appendChild(el("span", `dot dot-${teamId}`));
    title.appendChild(document.createTextNode(`Ditt lag: ${meta.noun}`));
    header.appendChild(title);
    header.appendChild(
      el(
        "span",
        `role-pill${you.role === "spymaster" ? " is-spymaster" : ""}`,
        you.role === "spymaster" ? "Lagledare" : "Spelare"
      )
    );
    body.appendChild(header);

    const groups = el("div", "team-intro-groups");

    const buildGroup = (label, list) => {
      if (list.length === 0) return null;
      const g = el("div", "team-intro-group");
      g.appendChild(el("span", "team-intro-label", label));
      const names = el("div", "team-intro-names");
      for (const p of list) {
        const isYou = p.id === snap.you_id;
        const chip = el("span", `team-intro-chip${isYou ? " is-you" : ""}`);
        chip.appendChild(document.createTextNode(p.name));
        if (isYou) chip.appendChild(el("span", "you-tag", "(du)"));
        names.appendChild(chip);
      }
      g.appendChild(names);
      return g;
    };

    const spyGroup = buildGroup("Lagledare", spymasters);
    const opGroup = buildGroup("Spelare", operatives);
    if (spyGroup) groups.appendChild(spyGroup);
    if (opGroup) groups.appendChild(opGroup);
    body.appendChild(groups);

    const progress = el("div", "team-intro-progress");
    progress.appendChild(el("div", "team-intro-progress-bar"));

    dom.teamIntroPopup.replaceChildren(body, progress);

    state.teamIntroTimer = window.setTimeout(() => {
      state.teamIntroTimer = null;
      dom.teamIntroPopup.classList.add("is-leaving");
      state.teamIntroFadeTimer = window.setTimeout(() => {
        hideTeamIntroPopup();
      }, 220);
    }, 3500);
  }

  function renderDevBar(snap, you, teams) {
    if (!snap.dev_mode) {
      dom.btnDevToggle.classList.add("hidden");
      closeDevPopover();
      return;
    }
    dom.btnDevToggle.classList.remove("hidden");
    dom.devBarButtons.replaceChildren();

    const options = [];
    for (const teamId of teams) {
      const short = TEAM_META[teamId].short;
      options.push({ team: teamId, role: "operative", label: `${short} spelare` });
      options.push({ team: teamId, role: "spymaster", label: `${short} ledare` });
    }
    options.push({ team: null, role: "operative", label: "Åskådare" });

    for (const opt of options) {
      const isActive = Boolean(
        you &&
          you.team === opt.team &&
          (opt.team === null || you.role === opt.role)
      );
      const cls = [
        "dev-switch-btn",
        opt.team ? `team-${opt.team}` : "team-none",
        isActive ? "is-active" : "",
      ]
        .filter(Boolean)
        .join(" ");
      const btn = el("button", cls, opt.label);
      btn.type = "button";
      btn.disabled = isActive;
      btn.addEventListener("click", () => {
        sendWs({ type: "set_assignment", team: opt.team, role: opt.role });
      });
      dom.devBarButtons.appendChild(btn);
    }
  }

  function renderScoreboard(snap, teams) {
    dom.gameScoreboard.replaceChildren();
    const eliminated = new Set(snap.eliminated_teams || []);

    for (const teamId of teams) {
      const meta = TEAM_META[teamId];
      const count = snap.remaining[teamId];
      const isElim = eliminated.has(teamId);
      const isActive =
        (snap.phase === "playing" && snap.active_team === teamId) ||
        (snap.phase === "finished" && snap.winner === teamId);

      const chip = el(
        "span",
        `bar-score team-${teamId}${isActive ? " is-active" : ""}${isElim ? " is-eliminated" : ""}`
      );
      chip.title = `${meta.noun}: ${count != null ? count : 0} kvar${isElim ? " (utslaget)" : ""}`;
      chip.appendChild(el("span", `bar-score-dot dot-${teamId}`));
      chip.appendChild(el("span", "bar-score-num", count != null ? String(count) : "0"));
      dom.gameScoreboard.appendChild(chip);
    }
  }

  function renderTurnBanner(snap, you, isHost, isSpymaster, isFinished) {
    const themeTeam = isFinished ? snap.winner : snap.active_team;
    dom.turnBanner.className = `game-bar theme-${themeTeam || "neutral"}`;
    dom.turnBannerActions.replaceChildren();

    if (isFinished) {
      const winnerMeta = snap.winner ? TEAM_META[snap.winner] : null;
      const reasonSuffix =
        snap.win_reason === "opponents_eliminated" ? " (svart)" : "";
      dom.turnBannerTitle.textContent = winnerMeta
        ? `${winnerMeta.definite} vann!${reasonSuffix}`
        : "Omgången är slut!";

      if (isHost) {
        const btnLobby = el("button", "btn btn-light btn-xs", "Till lobby");
        btnLobby.type = "button";
        btnLobby.addEventListener("click", () => sendWs({ type: "return_to_lobby" }));

        dom.turnBannerActions.appendChild(btnLobby);
      }
      return;
    }

    // Playing phase
    const activeMeta = snap.active_team ? TEAM_META[snap.active_team] : null;
    const activePossessive = activeMeta ? activeMeta.possessive : "Lagets";
    const eliminated = new Set(snap.eliminated_teams || []);
    const yourTeamEliminated = Boolean(you && you.team && eliminated.has(you.team));

    if (snap.can_click) {
      const opts = snap.options || {};
      const limit =
        opts.clue_count_in_app && opts.limit_guesses && snap.clue && snap.clue.count
          ? snap.clue.count
          : null;
      if (limit != null) {
        dom.turnBannerTitle.textContent = `Din tur (${snap.guesses_this_turn}/${limit})`;
      } else {
        dom.turnBannerTitle.textContent =
          snap.guesses_this_turn > 0
            ? `Din tur (${snap.guesses_this_turn})`
            : "Din tur";
      }

      const btnEnd = el("button", "btn btn-light btn-xs btn-end-turn-top", "Avsluta tur");
      btnEnd.type = "button";
      btnEnd.disabled = !snap.can_end_turn;
      if (!snap.can_end_turn) {
        btnEnd.title = "Gissa minst ett ord innan du avslutar turen";
      }
      btnEnd.addEventListener("click", () => {
        sendWs({ type: "end_turn", turn: snap.turn });
      });
      dom.turnBannerActions.appendChild(btnEnd);
    } else if (isSpymaster) {
      dom.turnBannerTitle.textContent = `${activeMeta ? activeMeta.noun : "Lag"} · Ledare`;
    } else if (yourTeamEliminated) {
      dom.turnBannerTitle.textContent = `${activeMeta ? activeMeta.noun : "Lag"} · Utslaget`;
    } else {
      dom.turnBannerTitle.textContent = `${activePossessive} tur`;
      if (you && you.team === null) {
        const btnJoinTeam = el("button", "btn btn-outline-light btn-xs", "Välj lag");
        btnJoinTeam.type = "button";
        btnJoinTeam.addEventListener("click", openGameMenuModal);
        dom.turnBannerActions.appendChild(btnJoinTeam);
      }
    }
  }

  function formatTimerMs(ms) {
    const totalSecs = Math.max(0, Math.ceil(ms / 1000));
    const mins = Math.floor(totalSecs / 60);
    const secs = totalSecs % 60;
    return `${mins}:${String(secs).padStart(2, "0")}`;
  }

  function stopTurnTimer() {
    if (state.timerTickInterval) {
      clearInterval(state.timerTickInterval);
      state.timerTickInterval = null;
    }
    state.timerDeadlineMs = null;
    state.timerRemainingMs = null;
    state.timerPaused = false;
    if (dom.gameTimerPill) {
      dom.gameTimerPill.classList.add("hidden");
      dom.gameTimerPill.classList.remove("is-urgent", "is-paused");
    }
  }

  function renderTurnTimer() {
    if (!dom.gameTimerPill) return;
    let remainingMs = state.timerRemainingMs;
    if (!state.timerPaused && state.timerDeadlineMs != null) {
      remainingMs = Math.max(0, state.timerDeadlineMs - Date.now());
    }
    if (remainingMs == null) {
      dom.gameTimerPill.classList.add("hidden");
      return;
    }
    dom.gameTimerPill.classList.remove("hidden");
    const prefix = state.timerPaused ? "⏸ " : "⏱ ";
    dom.gameTimerPill.textContent = `${prefix}${formatTimerMs(remainingMs)}`;
    dom.gameTimerPill.classList.toggle("is-paused", state.timerPaused);
    dom.gameTimerPill.classList.toggle("is-urgent", !state.timerPaused && remainingMs <= 30000);
  }

  function syncTurnTimer(snap) {
    const opts = snap.options || {};
    if (snap.phase !== "playing" || !opts.turn_timer_enabled || snap.turn_remaining_ms == null) {
      stopTurnTimer();
      return;
    }

    state.timerPaused = Boolean(snap.turn_timer_paused);
    state.timerRemainingMs = snap.turn_remaining_ms;
    state.timerDeadlineMs = state.timerPaused ? null : Date.now() + snap.turn_remaining_ms;

    renderTurnTimer();
    if (!state.timerTickInterval) {
      state.timerTickInterval = window.setInterval(renderTurnTimer, 250);
    }
  }

  function renderClueBar(snap, you, isFinished) {
    const opts = snap.options || {};
    const requiresClue = Boolean(opts.written_clues || opts.clue_count_in_app);

    if (isFinished || !requiresClue) {
      hideClueIntroPopup();
      dom.viewGame.classList.remove("has-second-bar");
      dom.clueBar.classList.add("hidden");
      dom.clueBar.classList.remove("is-approval", "is-your-action", "is-inline-capable");
      dom.gameBarClue.classList.add("hidden");
      dom.gameBarClue.replaceChildren();
      return;
    }

    dom.viewGame.classList.add("has-second-bar");
    dom.clueBar.classList.remove("hidden");
    const turnKey = `${snap.room_code}:${snap.round}:${snap.turn}:${snap.turn_phase}`;
    if (state.lastClueTurnKey !== turnKey) {
      state.lastClueTurnKey = turnKey;
      if (snap.turn_phase === "waiting_for_clue") {
        dom.inputClueWord.value = "";
        dom.inputClueCount.value = "1";
      }
    }

    const activeMeta = snap.active_team ? TEAM_META[snap.active_team] : null;
    const activePossessive = activeMeta ? activeMeta.possessive : "Lagets";
    const isApproval = snap.turn_phase === "pending_approval";
    const isClueAction = Boolean(snap.can_submit_clue || snap.can_approve_clue);
    dom.clueBar.classList.toggle("is-approval", isApproval);
    dom.clueBar.classList.toggle("is-your-action", isClueAction);
    dom.clueBar.classList.toggle("is-inline-capable", !isClueAction);

    if (snap.can_submit_clue) {
      dom.gameBarClue.classList.add("hidden");
      dom.gameBarClue.replaceChildren();
      dom.clueSubmitForm.classList.remove("hidden");
      dom.clueStatusArea.classList.add("hidden");

      dom.inputClueWord.classList.toggle("hidden", !opts.written_clues);
      dom.inputClueWord.required = Boolean(opts.written_clues);

      dom.clueCountWrap.classList.toggle("hidden", !opts.clue_count_in_app);
      dom.inputClueCount.required = Boolean(opts.clue_count_in_app);
      if (opts.clue_count_in_app && snap.active_team && snap.remaining) {
        const rem = snap.remaining[snap.active_team];
        const maxVal = rem != null && rem > 0 ? rem : 25;
        dom.inputClueCount.max = String(maxVal);
      }
      dom.btnSubmitClue.textContent = opts.written_clues && opts.clue_approval
        ? "Skicka för godkännande"
        : "Skicka ledtråd";
      return;
    }

    dom.clueSubmitForm.classList.add("hidden");
    dom.clueStatusArea.classList.remove("hidden");
    dom.clueStatusArea.replaceChildren();
    dom.gameBarClue.replaceChildren();

    if (snap.turn_phase === "waiting_for_clue") {
      dom.clueStatusArea.appendChild(
        el("span", "muted-text", `Väntar på ledtråd från ${activePossessive.toLowerCase()} lagledare...`)
      );
      dom.gameBarClue.classList.remove("hidden");
      dom.gameBarClue.appendChild(el("span", "bar-clue-status", "Väntar på ledtråd..."));
      return;
    }

    if (snap.turn_phase === "pending_approval") {
      const clue = snap.clue;
      if (!clue) {
        dom.clueStatusArea.appendChild(
          el("span", "muted-text", "Väntar på att motståndarnas lagledare godkänner ledtråden...")
        );
        dom.gameBarClue.classList.remove("hidden");
        dom.gameBarClue.appendChild(el("span", "bar-clue-status", "Väntar på godkännande..."));
        return;
      }

      const pill = el("span", "clue-pill");
      if (clue.word) pill.appendChild(el("span", "", clue.word));
      if (clue.count != null) pill.appendChild(el("span", "clue-count-badge", String(clue.count)));

      if (snap.can_approve_clue) {
        dom.gameBarClue.classList.add("hidden");
        dom.clueStatusArea.appendChild(el("span", "", "Godkänn ledtråd:"));
        dom.clueStatusArea.appendChild(pill);

        const actions = el("span", "clue-approval-actions");
        const btnApprove = el("button", "btn btn-approve btn-xs", "Godkänn");
        btnApprove.type = "button";
        btnApprove.addEventListener("click", () => {
          sendWs({ type: "review_clue", approve: true, turn: snap.turn });
        });

        const btnReject = el("button", "btn btn-danger btn-xs", "Neka");
        btnReject.type = "button";
        btnReject.addEventListener("click", () => {
          sendWs({ type: "review_clue", approve: false, turn: snap.turn });
        });

        actions.appendChild(btnApprove);
        actions.appendChild(btnReject);
        dom.clueStatusArea.appendChild(actions);
      } else {
        const approvedCount = (clue.approved_by_teams || []).length;
        const requiredCount = (clue.required_approval_teams || []).length;
        const progress = requiredCount > 1 ? ` (${approvedCount}/${requiredCount} godkända)` : "";
        const youApproved = Boolean(
          you && you.team && (clue.approved_by_teams || []).includes(you.team)
        );
        const prefix = youApproved ? "Ditt lag godkände:" : "Väntar på godkännande:";
        dom.clueStatusArea.appendChild(el("span", "", prefix));
        dom.clueStatusArea.appendChild(pill);
        if (progress) dom.clueStatusArea.appendChild(el("span", "muted-text", progress));

        dom.gameBarClue.classList.remove("hidden");
        const barPill = el("span", "bar-clue-pill is-pending");
        if (clue.word) barPill.appendChild(el("span", "bar-clue-word", clue.word));
        if (clue.count != null) barPill.appendChild(el("span", "bar-clue-count", String(clue.count)));
        dom.gameBarClue.appendChild(barPill);
        dom.gameBarClue.appendChild(
          el("span", "bar-clue-status", requiredCount > 1 ? `${approvedCount}/${requiredCount}` : "Väntar")
        );
      }
      return;
    }

    // Guessing phase
    const clue = snap.clue;
    if (clue) {
      dom.clueStatusArea.appendChild(el("span", "muted-text", "Ledtråd:"));
      const pill = el("span", "clue-pill");
      if (clue.word) pill.appendChild(el("span", "", clue.word));
      if (clue.count != null) {
        pill.appendChild(el("span", "clue-count-badge", String(clue.count)));
      }
      dom.clueStatusArea.appendChild(pill);

      if (opts.clue_count_in_app && opts.limit_guesses && clue.count != null) {
        dom.clueStatusArea.appendChild(
          el("span", "muted-text", `Gissningar: ${snap.guesses_this_turn}/${clue.count}`)
        );
      }

      if (snap.can_click) {
        const btnEndSub = el("button", "btn btn-secondary btn-xs btn-end-turn-sub", "Avsluta tur");
        btnEndSub.type = "button";
        btnEndSub.disabled = !snap.can_end_turn;
        btnEndSub.addEventListener("click", () => {
          sendWs({ type: "end_turn", turn: snap.turn });
        });
        dom.clueStatusArea.appendChild(btnEndSub);
      }

      dom.gameBarClue.classList.remove("hidden");
      const barPill = el("span", "bar-clue-pill");
      if (clue.word) barPill.appendChild(el("span", "bar-clue-word", clue.word));
      if (clue.count != null) {
        barPill.appendChild(el("span", "bar-clue-count", String(clue.count)));
      }
      dom.gameBarClue.appendChild(barPill);

      const popupTurnKey = `${snap.room_code}:${snap.round}:${snap.turn}`;
      if (state.lastCluePopupTurnKey !== popupTurnKey) {
        state.lastCluePopupTurnKey = popupTurnKey;
        showClueIntroPopup(snap, clue);
      }
    } else {
      dom.gameBarClue.classList.add("hidden");
    }
  }

  function hideClueIntroPopup() {
    if (state.clueIntroTimer) {
      clearTimeout(state.clueIntroTimer);
      state.clueIntroTimer = null;
    }
    if (state.clueIntroFlyTimer) {
      clearTimeout(state.clueIntroFlyTimer);
      state.clueIntroFlyTimer = null;
    }
    if (dom.clueIntroPopup) {
      dom.clueIntroPopup.classList.add("hidden");
      dom.clueIntroPopup.classList.remove("is-flying", "team-blue", "team-red", "team-green");
      dom.clueIntroPopup.style.transform = "";
      dom.clueIntroPopup.style.opacity = "";
      dom.clueIntroPopup.replaceChildren();
    }
  }

  function flyClueIntroPopupToHeader() {
    if (!dom.clueIntroPopup || dom.clueIntroPopup.classList.contains("hidden")) return;
    if (dom.clueIntroPopup.classList.contains("is-flying")) return;

    if (state.clueIntroTimer) {
      clearTimeout(state.clueIntroTimer);
      state.clueIntroTimer = null;
    }

    const prefersReduced =
      window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (prefersReduced) {
      hideClueIntroPopup();
      return;
    }

    // Pick whichever target pill is currently visible (landscape top bar vs portrait clue bar)
    const barPill = dom.gameBarClue.querySelector(".bar-clue-pill");
    const stripPill = dom.clueStatusArea.querySelector(".clue-pill");
    let targetEl = null;
    for (const candidate of [barPill, stripPill]) {
      if (!candidate) continue;
      const r = candidate.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) {
        targetEl = candidate;
        break;
      }
    }

    const fromRect = dom.clueIntroPopup.getBoundingClientRect();
    dom.clueIntroPopup.classList.add("is-flying");

    if (targetEl) {
      const toRect = targetEl.getBoundingClientRect();
      const dx = toRect.left + toRect.width / 2 - (fromRect.left + fromRect.width / 2);
      const dy = toRect.top + toRect.height / 2 - (fromRect.top + fromRect.height / 2);
      const scale = Math.max(0.25, Math.min(0.65, toRect.width / Math.max(1, fromRect.width)));

      // Force layout before applying target transform so the transition animates smoothly
      void dom.clueIntroPopup.offsetWidth;
      dom.clueIntroPopup.style.transform = `translate(calc(-50% + ${dx}px), calc(-50% + ${dy}px)) scale(${scale})`;
      dom.clueIntroPopup.style.opacity = "0";
    } else {
      void dom.clueIntroPopup.offsetWidth;
      dom.clueIntroPopup.style.transform = "translate(-50%, -80%) scale(0.75)";
      dom.clueIntroPopup.style.opacity = "0";
    }

    state.clueIntroFlyTimer = window.setTimeout(() => {
      hideClueIntroPopup();
      if (targetEl && targetEl.isConnected) {
        targetEl.classList.remove("just-landed");
        void targetEl.offsetWidth;
        targetEl.classList.add("just-landed");
      }
    }, 330);
  }

  function showClueIntroPopup(snap, clue) {
    hideClueIntroPopup();
    if (!dom.clueIntroPopup || !clue) return;

    const teamId = snap.active_team || "blue";
    const meta = TEAM_META[teamId];
    dom.clueIntroPopup.className = `clue-intro-popup team-${teamId}`;
    dom.clueIntroPopup.style.transform = "";
    dom.clueIntroPopup.style.opacity = "";
    dom.clueIntroPopup.title = "Klicka för att stänga";

    const labelText = meta ? `${meta.possessive} ledtråd` : "Ledtråd";
    dom.clueIntroPopup.appendChild(el("div", "clue-intro-label", labelText));

    const main = el("div", "clue-intro-main");
    if (clue.word) {
      main.appendChild(el("span", "clue-intro-word", clue.word));
    }
    if (clue.count != null) {
      main.appendChild(el("span", "clue-intro-count", String(clue.count)));
    }
    dom.clueIntroPopup.appendChild(main);

    state.clueIntroTimer = window.setTimeout(() => {
      state.clueIntroTimer = null;
      flyClueIntroPopupToHeader();
    }, 2000);
  }

  function submitClueForm(evt) {
    if (evt) evt.preventDefault();
    const snap = state.snapshot;
    if (!snap || !snap.can_submit_clue) return;

    const opts = snap.options || {};
    let word = null;
    if (opts.written_clues) {
      word = dom.inputClueWord.value.trim();
      if (!word) {
        showToast("Skriv en ledtråd först.", "error");
        dom.inputClueWord.focus();
        return;
      }
    }

    let count = null;
    if (opts.clue_count_in_app) {
      const parsed = Number.parseInt(dom.inputClueCount.value, 10);
      if (!Number.isFinite(parsed) || parsed < 1 || parsed > 25) {
        showToast("Ange ett giltigt antal ord (1–25).", "error");
        dom.inputClueCount.focus();
        return;
      }
      count = parsed;
    }

    sendWs({
      type: "submit_clue",
      word,
      count,
      turn: snap.turn,
    });
  }

  function renderBoard(snap, isSpymaster, isFinished, isNewRound) {
    const boardClasses = ["board"];
    if (isSpymaster) boardClasses.push("board-spymaster");
    if (isFinished) boardClasses.push("board-finished");
    if (snap.active_team && !isFinished) boardClasses.push(`active-${snap.active_team}`);
    dom.board.className = boardClasses.join(" ");

    const newlyRevealed = new Set();

    dom.board.replaceChildren();

    for (const card of snap.board) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.setAttribute("role", "gridcell");

      const classes = ["card-tile"];
      const clickable = Boolean(snap.can_click && !card.revealed && !isFinished);
      const hasColor = Boolean(card.color);

      if (card.revealed) {
        classes.push("is-revealed");
        if (hasColor) classes.push(`color-${card.color}`);
        if (!isNewRound && !state.prevRevealedIndices.has(card.index)) {
          classes.push("just-revealed");
          newlyRevealed.add(card.index);
        }
      } else {
        if (hasColor) {
          classes.push("is-key-view", `color-${card.color}`);
        }
        if (clickable) {
          classes.push("is-clickable");
        }
      }

      btn.className = classes.join(" ");
      btn.disabled = !clickable;

      // Word text — 100% of tile space belongs to the word
      btn.appendChild(el("span", "card-word", card.word));

      // Accessible tooltip / aria-label
      const colorInfo = hasColor ? CARD_COLOR_META[card.color] : null;
      if (card.revealed) {
        const byPart = card.revealed_by ? ` — valt av ${card.revealed_by}` : "";
        const label = `${card.word}: ${colorInfo ? colorInfo.label : "Visat"}${byPart}`;
        btn.title = label;
        btn.setAttribute("aria-label", label);
      } else if (hasColor && colorInfo) {
        const label = `${card.word}: ${colorInfo.label} (ej gissat)`;
        btn.title = label;
        btn.setAttribute("aria-label", label);
      } else {
        btn.setAttribute("aria-label", card.word);
      }

      // Strict click handler ONLY when clickable
      if (clickable) {
        btn.addEventListener("click", () => {
          if (
            state.pendingReveal &&
            state.pendingReveal.index === card.index &&
            state.pendingReveal.turn === snap.turn
          ) {
            return;
          }
          clearPendingReveal();
          state.pendingReveal = {
            index: card.index,
            turn: snap.turn,
            timer: window.setTimeout(() => {
              state.pendingReveal = null;
            }, 1500),
          };
          sendWs({
            type: "reveal_card",
            index: card.index,
            turn: snap.turn,
          });
        });
      }

      dom.board.appendChild(btn);
    }

    for (const idx of newlyRevealed) {
      state.prevRevealedIndices.add(idx);
    }
  }

  function renderGameDrawer(snap, you, isHost, isFinished, teams) {
    // Grouped players
    dom.drawerTeams.replaceChildren();
    for (const teamId of teams) {
      const meta = TEAM_META[teamId];
      const box = el("div", "drawer-team-box");
      const heading = el("div", `drawer-team-title team-${teamId}`);
      heading.appendChild(el("span", `dot dot-${teamId}`));
      heading.appendChild(document.createTextNode(meta.noun));
      box.appendChild(heading);

      const members = snap.players
        .filter((p) => p.team === teamId)
        .sort((a, b) => (a.role === b.role ? 0 : a.role === "spymaster" ? -1 : 1));

      if (members.length === 0) {
        box.appendChild(el("div", "empty-slot", "Inga spelare"));
      } else {
        const ul = el("ul", "drawer-player-list");
        for (const p of members) {
          const li = el("li", `drawer-player-item${p.connected ? "" : " is-offline"}`);
          li.appendChild(el("span", `dot ${p.connected ? "dot-online" : "dot-offline"}`));
          li.appendChild(el("span", "", p.name));
          if (p.id === snap.you_id) li.appendChild(el("span", "you-tag", "(du)"));
          li.appendChild(
            el(
              "span",
              `role-pill${p.role === "spymaster" ? " is-spymaster" : ""}`,
              p.role === "spymaster" ? "Lagledare" : "Spelare"
            )
          );
          if (p.is_host) li.appendChild(el("span", "badge badge-host", "👑"));
          if (isHost && !p.connected && p.id !== snap.you_id) {
            li.appendChild(buildKickOfflineButton(p));
          }
          ul.appendChild(li);
        }
        box.appendChild(ul);
      }
      dom.drawerTeams.appendChild(box);
    }

    const spectators = snap.players.filter((p) => p.team === null);
    if (spectators.length > 0) {
      const box = el("div", "drawer-team-box");
      box.appendChild(el("div", "drawer-team-title", "Åskådare"));
      const ul = el("ul", "drawer-player-list");
      for (const p of spectators) {
        const li = el("li", `drawer-player-item${p.connected ? "" : " is-offline"}`);
        li.appendChild(el("span", `dot ${p.connected ? "dot-online" : "dot-offline"}`));
        li.appendChild(el("span", "", p.name));
        if (p.id === snap.you_id) li.appendChild(el("span", "you-tag", "(du)"));
        if (p.is_host) li.appendChild(el("span", "badge badge-host", "👑"));
        if (isHost && !p.connected && p.id !== snap.you_id) {
          li.appendChild(buildKickOfflineButton(p));
        }
        ul.appendChild(li);
      }
      box.appendChild(ul);
      dom.drawerTeams.appendChild(box);
    }

    // Mid-game role actions
    dom.drawerRoleActions.replaceChildren();
    if (you) {
      if (you.team === null) {
        const eliminated = new Set(snap.eliminated_teams || []);
        dom.drawerRoleActions.appendChild(el("span", "drawer-section-label", "Hoppa in i ett lag"));
        const btnWrap = el("div", "role-action-buttons");
        for (const teamId of teams) {
          const meta = TEAM_META[teamId];
          const isElim = !isFinished && eliminated.has(teamId);
          const bOp = el("button", "btn btn-secondary btn-xs", `Spelare (${meta.short})`);
          bOp.type = "button";
          bOp.disabled = isElim;
          if (isElim) bOp.title = "Det laget är utslaget denna omgång";
          bOp.addEventListener("click", () => {
            sendWs({ type: "set_assignment", team: teamId, role: "operative" });
          });
          const bSpy = el("button", "btn btn-secondary btn-xs", `Lagledare (${meta.short})`);
          bSpy.type = "button";
          bSpy.disabled = isElim;
          if (isElim) bSpy.title = "Det laget är utslaget denna omgång";
          bSpy.addEventListener("click", () => {
            sendWs({ type: "set_assignment", team: teamId, role: "spymaster" });
          });
          btnWrap.appendChild(bOp);
          btnWrap.appendChild(bSpy);
        }
        dom.drawerRoleActions.appendChild(btnWrap);
      } else if (you.role === "operative" && !isFinished) {
        dom.drawerRoleActions.appendChild(el("span", "drawer-section-label", "Din roll"));
        const btnWrap = el("div", "role-action-buttons");
        const bSpy = el(
          "button",
          "btn btn-secondary btn-xs",
          `Byt till lagledare (${TEAM_META[you.team].short})`
        );
        bSpy.type = "button";
        bSpy.addEventListener("click", () => {
          sendWs({ type: "set_assignment", team: you.team, role: "spymaster" });
        });
        const bSpec = el("button", "btn btn-secondary btn-xs", "Bli åskådare");
        bSpec.type = "button";
        bSpec.addEventListener("click", () => {
          sendWs({ type: "set_assignment", team: null, role: "operative" });
        });
        btnWrap.appendChild(bSpy);
        btnWrap.appendChild(bSpec);
        dom.drawerRoleActions.appendChild(btnWrap);
      } else if (you.role === "spymaster" && !isFinished) {
        dom.drawerRoleActions.appendChild(
          el(
            "span",
            "muted-text",
            "Som lagledare ser du alla färger och kan byta roll igen när omgången är slut."
          )
        );
      }
    }

    // Host controls
    if (isHost) {
      dom.drawerHostControls.classList.remove("hidden");
      dom.btnForceEndTurn.classList.toggle("hidden", isFinished);
    } else {
      dom.drawerHostControls.classList.add("hidden");
    }
  }

  // =========================================================================
  // Modals (Rules & Confirm)
  // =========================================================================

  function openGameMenuModal() {
    closeDevPopover();
    dom.modalGameMenu.classList.remove("hidden");
  }

  function closeGameMenuModal() {
    dom.modalGameMenu.classList.add("hidden");
  }

  function toggleDevPopover() {
    const isHidden = dom.devBar.classList.toggle("hidden");
    dom.btnDevToggle.setAttribute("aria-expanded", String(!isHidden));
  }

  function closeDevPopover() {
    dom.devBar.classList.add("hidden");
    dom.btnDevToggle.setAttribute("aria-expanded", "false");
  }

  function openRulesModal() {
    closeGameMenuModal();
    updateWordCountDisplays();
    dom.modalRules.classList.remove("hidden");
  }

  function closeRulesModal() {
    dom.modalRules.classList.add("hidden");
  }

  function openConfirmModal({ title, message, okLabel, onConfirm }) {
    closeGameMenuModal();
    dom.modalConfirmTitle.textContent = title;
    dom.modalConfirmMessage.textContent = message;
    dom.btnConfirmOk.textContent = okLabel || "Bekräfta";
    state.confirmCallback = onConfirm;
    dom.modalConfirm.classList.remove("hidden");
    dom.btnConfirmCancel.focus();
  }

  function closeConfirmModal() {
    state.confirmCallback = null;
    dom.modalConfirm.classList.add("hidden");
  }

  function closeAllModals() {
    closeGameMenuModal();
    closeRulesModal();
    closeConfirmModal();
    closeDevPopover();
  }

  // =========================================================================
  // Room Actions
  // =========================================================================

  function handleLeaveRoom() {
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      sendWs({ type: "leave_room" });
    } else {
      if (state.currentRoomCode) {
        removeRoomSession(state.currentRoomCode);
      }
      resetToLanding();
    }
  }

  function handleReturnToLobby() {
    if (state.snapshot && state.snapshot.phase === "playing") {
      openConfirmModal({
        title: "Avbryt pågående omgång?",
        message: "Spelplanen rensas och alla spelare återvänder till lobbyn.",
        okLabel: "Tillbaka till lobby",
        onConfirm: () => {
          sendWs({ type: "return_to_lobby" });
        },
      });
    } else {
      closeGameMenuModal();
      sendWs({ type: "return_to_lobby" });
    }
  }

  // =========================================================================
  // Event Listeners Wiring
  // =========================================================================

  function wireEvents() {
    // Landing Name Input
    dom.inputName.addEventListener("input", () => {
      saveName(dom.inputName.value.trim());
    });

    dom.inputName.addEventListener("keydown", (evt) => {
      if (evt.key === "Enter") {
        evt.preventDefault();
        if (state.activeTab === "create") {
          submitCreateRoom();
        } else {
          if (normalizeRoomCode(dom.inputRoomCode.value).length === 4) {
            submitJoinRoom();
          } else {
            dom.inputRoomCode.focus();
          }
        }
      }
    });

    // Landing Tabs
    dom.tabCreate.addEventListener("click", () => switchLandingTab("create"));
    dom.tabJoin.addEventListener("click", () => {
      switchLandingTab("join");
      if (dom.inputName.value.trim()) {
        dom.inputRoomCode.focus();
      }
    });

    // Room code input auto-uppercase & sanitize
    dom.inputRoomCode.addEventListener("input", () => {
      const cleaned = normalizeRoomCode(dom.inputRoomCode.value);
      if (dom.inputRoomCode.value !== cleaned) {
        dom.inputRoomCode.value = cleaned;
      }
    });

    // Form submissions
    dom.panelCreate.addEventListener("submit", submitCreateRoom);
    dom.panelJoin.addEventListener("submit", submitJoinRoom);

    // Lobby host options
    dom.lobbyOptWrittenClues.addEventListener("change", sendLobbyOptionsUpdate);
    dom.lobbyOptClueApproval.addEventListener("change", sendLobbyOptionsUpdate);
    dom.lobbyOptClueCount.addEventListener("change", sendLobbyOptionsUpdate);
    dom.lobbyOptLimitGuesses.addEventListener("change", sendLobbyOptionsUpdate);
    dom.lobbyOptTurnTimer.addEventListener("change", sendLobbyOptionsUpdate);
    dom.lobbyOptTurnTimerMins.addEventListener("change", sendLobbyOptionsUpdate);

    // Game clue submit form
    dom.clueSubmitForm.addEventListener("submit", submitClueForm);

    // Lobby Header Actions
    dom.btnCopyCode.addEventListener("click", async () => {
      if (!state.snapshot) return;
      const ok = await copyToClipboard(state.snapshot.room_code);
      if (ok) {
        flashButtonLabel(dom.btnCopyCode, "Kopierad!", "Kopiera kod");
      } else {
        showToast("Kunde inte kopiera rumskoden.", "error");
      }
    });

    dom.btnCopyLink.addEventListener("click", async () => {
      if (!state.snapshot) return;
      const url = `${window.location.origin}/room/${state.snapshot.room_code}`;
      const ok = await copyToClipboard(url);
      if (ok) {
        flashButtonLabel(dom.btnCopyLink, "Kopierad!", "Kopiera länk");
      } else {
        showToast("Kunde inte kopiera länken.", "error");
      }
    });

    dom.btnLobbyLeave.addEventListener("click", handleLeaveRoom);

    // Lobby Host Team Count Toggle
    dom.lobbyTeamCountHost.addEventListener("click", (evt) => {
      const btn = evt.target.closest("[data-set-team-count]");
      if (!btn) return;
      const count = Number(btn.dataset.setTeamCount);
      if (count === 2 || count === 3) {
        sendWs({ type: "set_team_count", team_count: count });
      }
    });

    // Lobby Spectator Button
    dom.btnBecomeSpectator.addEventListener("click", () => {
      sendWs({ type: "set_assignment", team: null, role: "operative" });
    });

    // Lobby Start Game
    dom.btnStartGame.addEventListener("click", () => {
      sendWs({ type: "start_game" });
    });

    // Game Topbar Actions
    dom.btnGameCopyLink.addEventListener("click", async () => {
      if (!state.snapshot) return;
      const url = `${window.location.origin}/room/${state.snapshot.room_code}`;
      const ok = await copyToClipboard(url);
      if (ok) {
        dom.gameCopyFeedback.textContent = "✓";
        showToast("Inbjudningslänk kopierad!", "success", 2200);
        window.setTimeout(() => {
          dom.gameCopyFeedback.textContent = "⎘";
        }, 1800);
      } else {
        showToast("Kunde inte kopiera länken.", "error");
      }
    });

    dom.btnOpenGameMenu.addEventListener("click", openGameMenuModal);
    dom.btnCloseGameMenu.addEventListener("click", closeGameMenuModal);
    dom.modalGameMenu.addEventListener("click", (evt) => {
      if (evt.target === dom.modalGameMenu) closeGameMenuModal();
    });

    dom.btnDevToggle.addEventListener("click", toggleDevPopover);
    dom.btnDevClose.addEventListener("click", closeDevPopover);

    dom.btnOpenRules.addEventListener("click", openRulesModal);
    dom.btnGameLeave.addEventListener("click", () => {
      closeGameMenuModal();
      handleLeaveRoom();
    });

    // Game Menu Host Controls
    dom.btnForceEndTurn.addEventListener("click", () => {
      closeGameMenuModal();
      sendWs({ type: "force_end_turn" });
    });

    dom.btnReturnLobby.addEventListener("click", handleReturnToLobby);

    // Rules Modal
    dom.btnCloseRules.addEventListener("click", closeRulesModal);
    dom.btnCloseRulesOk.addEventListener("click", closeRulesModal);
    dom.modalRules.addEventListener("click", (evt) => {
      if (evt.target === dom.modalRules) closeRulesModal();
    });

    // Confirm Modal
    dom.btnConfirmClose.addEventListener("click", closeConfirmModal);
    dom.btnConfirmCancel.addEventListener("click", closeConfirmModal);
    dom.btnConfirmOk.addEventListener("click", () => {
      const cb = state.confirmCallback;
      closeConfirmModal();
      if (typeof cb === "function") cb();
    });
    dom.modalConfirm.addEventListener("click", (evt) => {
      if (evt.target === dom.modalConfirm) closeConfirmModal();
    });

    // Escape closes modals
    document.addEventListener("keydown", (evt) => {
      if (evt.key === "Escape") {
        closeAllModals();
        hideTeamIntroPopup();
        hideClueIntroPopup();
      }
    });

    // Click to dismiss start-of-round team popup or fly clue popup early
    dom.teamIntroPopup.addEventListener("click", hideTeamIntroPopup);
    dom.clueIntroPopup.addEventListener("click", flyClueIntroPopupToHeader);

    // Mobile wake-up & network recovery
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") {
        verifyOrReconnectOnWake();
      }
    });

    window.addEventListener("online", () => {
      verifyOrReconnectOnWake();
    });
  }

  // =========================================================================
  // Initialization
  // =========================================================================

  function init() {
    wireEvents();
    fetchHealth();

    // Restore saved player display name
    const savedName = getSavedName();
    if (savedName) {
      dom.inputName.value = savedName;
      state.currentName = savedName;
    }

    // Check deep link (/room/CODE or ?room=CODE)
    const urlCode = getUrlRoomCode();
    if (urlCode && urlCode.length >= 4) {
      dom.inputRoomCode.value = urlCode;
      const savedSession = getRoomSession(urlCode);

      if (savedSession) {
        // Automatic reconnect using stored session token
        const nameToUse = savedSession.name || savedName || "Spelare";
        if (!dom.inputName.value) dom.inputName.value = nameToUse;
        state.currentName = nameToUse;
        switchLandingTab("join");
        dom.landingReconnectingText.textContent = `Återansluter till rum ${urlCode}...`;
        dom.landingReconnecting.classList.remove("hidden");

        state.pendingIntent = {
          type: "join",
          room_code: urlCode,
          name: nameToUse,
          player_token: savedSession.playerToken,
          isAutoReconnect: true,
        };
        setLandingBusy(true);
        connectWebSocket(false);
      } else {
        // New player opening an invite link: prefill code, switch to Join tab, focus Name
        switchLandingTab("join");
        window.requestAnimationFrame(() => {
          dom.inputName.focus();
        });
      }
    }
  }

  init();
})();

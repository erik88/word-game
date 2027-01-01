# AGENTS.md

Guidance for coding agents working on **Ordspel** (a self-hosted Swedish Codenames-inspired multiplayer game built with Rust/Axum and a zero-build static frontend).

## Project Layout

- `src/` — Rust/Axum server, WebSocket protocol, room management, game rules, and word list loading.
- `web/` — Zero-build vanilla frontend (`index.html`, `style.css`, `app.js`, `words.html`), embedded into the binary at compile time.
- `assets/words_sv.txt` — Built-in Swedish word list (one word per line; case-insensitively deduplicated).
- `tests/` — WebSocket and HTTP integration tests.

## UI & Design Principles

- **Mobile-first:** The app is primarily targeted at mobile users playing on phones. Screen space is precious—prioritize compact layouts, legible touch targets, and keeping the 5×5 game board maximized without unnecessary chrome.
- **Minimal, clutter-free interfaces:** Avoid redundant UI elements. Do not add duplicate dismiss controls (e.g., both an `✕` icon and an `Avbryt` button) or unnecessary headers/titles when the user's preceding action already makes the context obvious.
- **Direct, unmistakable interactions:** Controls should behave the way they look. Prefer real action buttons over mode toggles/tabs that look like buttons without performing the action (e.g., a button labeled "Skapa rum" should create a room directly, not merely switch a tab).
- **Swedish copy:** Keep all user-facing text in concise, natural Swedish.

## Verification

- Check JS syntax: `node --check web/app.js`
- Run unit and integration tests: `cargo test`
- Run locally: `cargo run`

# Ordspel

En snabb, självhållen multiplayer-server i Rust/Axum för **Ordspel** (ett svenskt Codenames-inspirerat lagspel) — optimerad för enkel drift på en Raspberry Pi eller lokal dator utan databas eller externa runtime-beroenden.

## Funktioner

- **Svenskt gränssnitt och ordlista** (187 inbyggda svenska ord, stöd för egen ordlista)
- **2- och 3-lagsläge** på en 5×5-spelplan (25 ord):
  - **2 lag (Blå & Röd):** 9 blå, 8 röda, 7 neutrala, 1 svart (svart = direkt förlust)
  - **3 lag (Blå, Röd & Grön):** 9 blå, 8 röda, 7 gröna, 1 svart (svart slår ut laget medan de andra två spelar vidare)
- **Muntliga ledtrådar, serverstyrd turordning:**
  - Endast lagledare ser kortens färger — spelare får aldrig osynliga färger skickade till klienten
  - Endast spelare i det aktiva laget kan klicka på ord eller avsluta turen
- **4-teckens rumskoder** med tvetydighetsfritt alfabet (inga `I`/`O`) och delbara länkar (`/room/ABCD`)
- **Automatisk återanslutning** via lagrad sessionstoken (behåller lag, roll och värdstatus)
- **Automatisk rensning** av tomma och inaktiva rum ur minnet
- **En enda fristående binär** — HTML, CSS, JS och standardordlista är inbäddade vid kompilering

---

## Köra lokalt

```bash
cargo run
```

Öppna sedan `http://localhost:3000` i webbläsaren.

### CLI-flaggor & miljövariabler

| Flagga | Miljövariabel | Standardvärde | Beskrivning |
| --- | --- | --- | --- |
| `--bind <ADDR:PORT>` | `BIND_ADDR` | `0.0.0.0:3000` | Adress och port att lyssna på |
| `--words <PATH>` | `WORDS_FILE` | *(inbyggd lista)* | Sökväg till egen ordlista |
| `--empty-room-ttl-secs <N>` | `EMPTY_ROOM_TTL_SECS` | `900` (15 min) | Sekunder innan tomt rum tas bort |
| `--inactive-room-ttl-secs <N>` | `INACTIVE_ROOM_TTL_SECS` | `14400` (4 tim) | Sekunder innan inaktivt rum tas bort |
| `--dev` | `DEV_MODE` | `false` | Utvecklarläge: starta ensam, byt lag/roll fritt under spel och ladda `web/` direkt från disk |
| — | `RUST_LOG` | `info` | Loggnivå (t.ex. `info`, `debug`) |

Exempel:

```bash
# Snabb lokal testning i en enda webbläsare (med live-omladdning av web/):
cargo run -- --dev

# Med anpassad port och egen ordlista:
cargo run -- --bind 127.0.0.1:8080 --words ./mina_ord.txt
```

Hälsokontroll finns på `GET /api/health` och returnerar JSON med antal aktiva rum och ord i ordlistan.

---

## Egen ordlista

Ordlistan måste innehålla minst **25 unika ord** (dubbletter filtreras bort skiftlägesokänsligt). Två format stöds:

**Klartext (`.txt`)** — ett ord per rad; tomrader och kommentarer med `#` ignoreras:

```text
# Min egen ordlista
Sverige
köttbulle
isberg
...
```

**JSON-array (`.json`)**:

```json
["Sverige", "köttbulle", "isberg"]
```

---

## Driftsättning på Raspberry Pi

Eftersom alla webbfiler (`index.html`, `style.css`, `app.js`) och standardordlistan är inbäddade i binären behövs **inga extra filer eller runtime-beroenden** på Raspberry Pi:n.

### Alternativ A: Bygg direkt på Raspberry Pi

```bash
# Installera Rust om det inte redan finns
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"

# Bygg release-binären
cargo build --release
```

Binären skapas på `target/release/ordspel`.

### Alternativ B: Korskompilera från Linux-dator (snabbare)

Välj mål utifrån Raspberry Pi OS-version:
- **64-bit Raspberry Pi OS (Pi 3/4/5):** `aarch64-unknown-linux-gnu`
- **32-bit Raspberry Pi OS:** `armv7-unknown-linux-gnueabihf`

Med [`cargo-zigbuild`](https://github.com/rust-cross/cargo-zigbuild) (eller [`cross`](https://github.com/cross-rs/cross)):

```bash
# Exempel för 64-bit Raspberry Pi OS med cargo-zigbuild
rustup target add aarch64-unknown-linux-gnu
cargo zigbuild --release --target aarch64-unknown-linux-gnu

# Kopiera binären och systemd-filen till din Pi
scp target/release/ordspel deploy/ordspel.service pi@raspberrypi.local:/tmp/
# (eller target/aarch64-unknown-linux-gnu/release/ordspel vid korskompilering)
```

### Installera som `systemd`-tjänst

Kör följande på din Raspberry Pi:

```bash
# 1. Installera binären
sudo install -m 755 target/release/ordspel /usr/local/bin/ordspel

# 2. Skapa dedikerad systemanvändare och arbetskatalog
sudo useradd --system --no-create-home --shell /usr/sbin/nologin ordspel
sudo mkdir -p /var/lib/ordspel
sudo chown ordspel:ordspel /var/lib/ordspel

# 3. Installera och aktivera systemd-tjänsten
sudo install -m 644 deploy/ordspel.service /etc/systemd/system/ordspel.service
sudo systemctl daemon-reload
sudo systemctl enable --now ordspel

# 4. Kontrollera status och loggar
sudo systemctl status ordspel
journalctl -u ordspel -f
```

Anpassa port eller egen ordlista utan att ändra originalfilen:

```bash
sudo systemctl edit ordspel
```

```ini
[Service]
Environment=BIND_ADDR=127.0.0.1:3000
Environment=WORDS_FILE=/etc/ordspel/words.txt
```

---

## Reverse proxy för HTTPS + WebSockets (valfritt)

### Caddy (automatisk HTTPS via Let's Encrypt)

```caddyfile
ordspel.exempel.se {
    reverse_proxy 127.0.0.1:3000
}
```

Caddy hanterar WebSocket-uppgraderingar automatiskt.

### Nginx

```nginx
server {
    listen 80;
    server_name ordspel.exempel.se;

    location / {
        proxy_pass http://127.0.0.1:3000;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;

        # WebSocket-stöd (/ws)
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 3600s;
    }
}
```

---

## Utveckling & tester

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

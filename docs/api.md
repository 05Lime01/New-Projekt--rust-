# Externe API-Dokumentation (Phase 8)

Stand: v1 · Basis-Pfad: `/api/v1/external/v1` · Versionierung im Pfad,
Änderungen an v1 brechen nichts – neue Versionen erhalten eigenen Pfad.

## Authentifizierung

- **REST:** Header `X-API-Key: dbk_<64 Hexzeichen>`
- **WebSocket:** Query-Parameter `?key=dbk_...` (Browser können beim WS-Upgrade keine Header setzen)
- Schlüssel werden **nur als SHA-256-Hash** gespeichert; das Klartext-Geheimnis
  wird genau einmal bei der Erstellung im Dashboard angezeigt.
- Widerruf/Ablauf werden sofort wirksam (`revoked_at`, `expires_at`).
- Jeder Zugriff wird validiert und mit `last_used_at` protokolliert.

## Scopes (granular, Spec §8)

| Scope | Zweck |
|---|---|
| `servers:read` | Serverliste lesen |
| `moderation:read` | Moderationsdaten (reserviert für künftige Endpunkte) |
| `tickets:read` | Ticketdaten (reserviert) |
| `stats:read` | Statistik-/Systemstatus-Endpunkte + WebSocket |

Ein Schlüssel ohne den geforderten Scope erhält `403`.

## Guild-Isolation (Spec §3)

Ein Schlüssel kann auf **einen** Server beschränkt werden (`guild_id` bei der
Erstellung). Ein solcher Schlüssel sieht und bearbeitet ausschließlich Daten
dieses Servers – Cross-Guild-Zugriffe werden serverseitig verweigert (`403`).

## Endpunkte

### `GET /servers` — Scope `servers:read`
Liste aller Server (oder nur des eigenen, bei Guild-Schlüsseln).
```json
{ "version": "v1", "servers": [
  { "guild_id": "141...", "name": "Mein Server", "enabled": true,
    "language": "de", "maintenance_mode": false } ] }
```

### `GET /servers/{guild_id}/stats` — Scope `stats:read`
Zählwerte eines Servers (Moderationsfälle, Tickets, Voice-Events, Aktiv-Status).

### `GET /system/status` — Scope `stats:read`
Monitoring-Snapshot (Uptime, Bot-Verbindung, DB-Status, RAM, CPU-Last,
Server-Anzahl, Fehler-Events 24 h).

### `GET /ws?key=<api-key>` — Scope `stats:read` (WebSocket)
Live-Feed: alle 5 Sekunden ein JSON-Snapshot.
- Globaler Schlüssel: `{ "type": "system", ...Statusdaten... }`
- Guild-Schlüssel: `{ "type": "guild", "guild_id": "...", "bot_connected": ..., "database": ... }`
- Verbindungsende: Client schickt `Close` oder trennt; Server schließt bei DB-Fehler.

Beispiel (Node.js):
```js
import WebSocket from 'ws';
const ws = new WebSocket('http://localhost:8080/api/v1/external/v1/ws?key=dbk_...');
ws.on('message', (m) => console.log(JSON.parse(m.toString())));
```

## Fehler

| Code | Bedeutung |
|---|---|
| 401 | Kein/Datenbankfehler bei der Schlüsselprüfung |
| 403 | Schlüssel ungültig/abgelaufen/widerrufen, Scope fehlt, Guild-Mismatch |
| 404 | Unbekannter Server (bei Guild-Schlüssel) |
| 429 | Rate-Limit überschritten (`Retry-After: 60` – 120 Anfragen/Minute pro Schlüssel, gilt auch für WS-Verbindungen) |
| 500 | Datenbankfehler |

## Dashboard-Verwaltung

Tab **API-Keys** (nur Bot-Besitzer): Schlüssel mit Name, Scopes und optionaler
Gültigkeit (Tage) erstellen, widerrufen. Verwaltung: `GET/POST /api/v1/apikeys`,
`POST /api/v1/apikeys/{id}/revoke` (Session-Auth, Owner-only).

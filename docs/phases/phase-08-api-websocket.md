# Phase 8: REST API, API-Keys & WebSocket

Status: ✅ implementiert & verifiziert

## 1. API-Key-Verwaltung (`crates/api/src/apikeys.rs`)

- Tabelle `api_key` existierte bereits seit Phase 1 (Migration 0001):
  `key_hash`, `scopes`, `guild_id`, `expires_at`, `revoked_at`, `last_used_at`
  → wiederverwendet (keine doppelte Implementierung).
- Schlüssel-Format `dbk_` + 32 Bytes Entropie; gespeichert **nur als
  SHA-256-Hash** (Spec §8), Klartext wird einmalig bei der Erstellung
  angezeigt.
- Endpunkte (Session-Auth, **nur Bot-Owner**):
  - `GET /api/v1/apikeys` (Liste ohne Secrets + gültige Scopes)
  - `POST /api/v1/apikeys` (Name, Scopes, optional Guild-Bindung, optional
    Ablauf in Tagen; validiert gegen `VALID_SCOPES`)
  - `POST /api/v1/apikeys/{id}/revoke` (Sofort-Widerruf, 404 bei Doppelnutzung)

## 2. Externe versionierte API (`crates/api/src/external.rs`)

Basis `/api/v1/external/v1` (Version im Pfad, Spec §13), Auth via
`X-API-Key`-Header, Scope-Zwang pro Route:

| Route | Scope |
|---|---|
| `GET /servers` | `servers:read` |
| `GET /servers/{guild_id}/stats` | `stats:read` |
| `GET /system/status` | `stats:read` |

Guild-Isolation (Spec §3): Schlüssel mit `guild_id` seeing nur diesen Server
(Snowflakes als Strings, keine JS-Zauberzahlen).

## 3. WebSocket-Live-Feed

`GET /api/v1/external/v1/ws?key=<api-key>` (Scope `stats:read`; Query-Param,
weil Browser beim WS-Upgrade keine Header senden). Push alle 5 s:
- globaler Schlüssel → `{type:"system", …Status…}`
- Guild-Schlüssel → kompaktes `{type:"guild", bot_connected, database}`

Auth **vor** dem Upgrade (schlechte Keys → sauberes 403, kein WS-Handshake).
Pre-authentifiziert + `tokio::select!` über Intervall/`socket.recv()`.
Axum um Feature `ws` erweitert.

## 4. Frontend

- Neuer Sidebar-Tab **API-Keys** (`ApiKeysView.tsx`): Erstellen-Formular mit
  Scope-Chips + Gültigkeit, Liste mit Status-Badges, Widerruf, Einmal-Anzeige
  des Klartext-Schlüssels mit Kopier-Hinweis.
- `api.ts`: Typen + `getApiKeys`/`createApiKey`/`revokeApiKey`/`VALID_SCOPES`.

## 5. Doku

`docs/api.md`: Versionierung, Auth, Scopes, Guild-Isolation, alle Endpunkte
mit Beispielen, WebSocket (inkl. Node.js-Snippet), Fehlercodes.

## 6. Tests & Verifikation

- **96/96 Tests** grün (5 neue: Hash-Generierung, Create→List→Revoke-Roundtrip
  inkl. „Plaintext nie gespeichert", Scope-/Namens-Validierung, Owner-only,
  Auth-Pflicht/Scope/Revocation in `authenticate_key`).
- `clippy -D warnings` / `fmt` sauber, `tsc --noEmit` + `npm run build` ok.
- Live-Smoke: `healthz` 200 · `/api/v1/external/v1/servers` ohne/falschen Key
  → **403** · `/api/v1/apikeys` ohne Login → **401** · WS ohne Upgrade-Header
  → 400 (korrekt) · Bot läuft, DB-Backup vorher: `/tmp/db-backup-pre-phase8.db`.

## 7. Offene Punkte

- `moderation:read`/`tickets:read` sind definierte, aber noch ungenutzte
  Scopes (reserviert für künftige externe Endpunkte).
- ~~Rate Limiting der externen API (Spec §8)~~ → ✅ in Phase 9 umgesetzt (120 Req/min pro Key, siehe phase-09-bericht).

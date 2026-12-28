# Phase 9: Qualitätssicherung

Status: ✅ durchgeführt

## 1. Sicherheitsaudit

| Prüfung | Ergebnis |
|---|---|
| SQL-Injection | ✅ Keine string-konkatenierten Queries – alle Zugriffe parametrisiert (sqlx `?`-Binds); dynamische Spaltenlisten nur aus festen internen Konstanten (`SERVER_COLUMNS`) |
| XSS | ✅ Kein `dangerouslySetInnerHTML`/`innerHTML` im Frontend; React escapt standardmäßig |
| Secrets im Log | ✅ Keine Tokens/Cookie-Werte/Keys im Klartext geloggt (geprüft: nur `user_id`, `key_id`, Fehlerobjekte) |
| Cookie-Flags | ✅ `oauth_state`: HttpOnly+SameSite=Lax; Session-Cookie: nicht-HttpOnly ist dokumentierter, bewusster Trade-off des Fragment-Handoffs (XSS-Schutz via SameSite + Scope-Validierung) |
| Pfad-Traversal (Backups) | ✅ Restore validiert Filename gegen `/`, Backslash und `..`; IDs kommen aus der DB, nicht vom Client |
| Route×Auth-Matrix | ✅ 34 Routen: alle `/api/v1/*` außer `healthz`/`api_health`/`session*`/`auth/*`/`external/*` verlangt Session oder API-Key + Scope; Owner-Endpunkte (Server-State, Backups, API-Keys, System-Events) zusätzlich owner-geprüft |
| Guild-Isolation | ✅ Stichproben Tickets/TempVoice/Security: alle Queries filtern `guild_id`; RBAC `ensure_access` + API-Key-Guild-Bindung auf Route-Ebene |
| DB-Härtung | ✅ Pool: max 5 Conns, busy_timeout 10 s, acquire_timeout 10 s; FK-Prüfung pro Verbindung |
| Indizes | ✅ 21 `CREATE INDEX` über alle Migrationen (Guild-Filter, Zeitreihen, Unique-Constraints) |

## 2. Gefunden & behoben

- ❌→✅ **Rate Limiting der externen API fehlte** (Spec §8, in Phase 8 als
  offen markiert). Umgesetzt: In-Memory-Fixed-Window **120 Anfragen/Minute
  pro API-Key** (bewusst ohne Redis – Single-Process-Betrieb, Spec §14).
  Gilt auch für WebSocket-Verbindungsversuche (kein Bypass durch
  Reconnect). Antwort: `429` + `Retry-After: 60`.
  Live verifiziert: 126. Anfrage → 429 mit korrektem Header.

## 3. Tests

- **98/98 Tests** grün (2 neue Rate-Limit-Tests: Budget-Grenze,
  Key-Isolation).
- `cargo clippy --all-targets -D warnings`: 0 Fehler.
- `cargo fmt`: sauber.
- Vor Änderung: DB-Backup `/tmp/db-backup-pre-phase9.db`.

## 4. Bewusste Restrisiken / Offene Punkte

| Punkt | Bewertung |
|---|---|
| Session-Cookie ohne HttpOnly | Bewusster Trade-off (Fragment-Handoff); mitigiert durch SameSite=Lax + HTTPS-Empfehlung bei Exposure |
| Rate-Limit-Zähler in-memory | Bei Prozess-Neustart zurückgesetzt – akzeptabel (Spez erlaubt Redis „bei Bedarf") |
| TOTP-2FA | Schema bereit, UI/Verdrahtung offen (optional laut Spec §8) |
| E2E-Tests (echte Discord-Interaktion) | Manuell verifiziert (Phasen 3–8); automatisierte E2E gegen Discord-API bewusst nicht (flaky, teuer) |
| Dashboard-User-Verwaltung (Rollen zuweisen) | Aktuell via DB; UI als Kandidat für Phase 10 |
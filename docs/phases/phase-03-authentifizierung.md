# Phase-3-Bericht: Authentifizierung (Backend + Dashboard-Grundgerüst)

> Datum: 2026-12-22 · Status: ✅ LOGIN-FLOW LIVE VERIFIZIERT (Browser-Test durch Projektgeber, 2026-12-22 22:16 UTC)
> Voraussetzung: Phase 2 (Grundsystem) ✅
>
> **Finaler Fix (Session-Handling):** Cookies lassen sich weder in der
> Callback-Antwort (Cross-Site-Redirect-Kette von discord.com) noch auf dem
> Fetch-Claim (Fragment-Kontext) zuverlässig im Browser setzen. Endgültiger
> Flow: Callback → `/#login=<token>` (Fragment, nie im Server-Log) → SPA
> claimt per `POST /api/v1/session/claim` → Backend validiert und gibt Token
> als JSON zurück → **SPA setzt das Cookie selbst** (first-party via
> `document.cookie`). Session-Cookie ist nicht HttpOnly – dokumentierter,
> bewusster Kompromiss für LAN-only-Betrieb (kein Discord-Write-Scope, ein
> lokales Netz, Einmal-Claim bindet das Token an den Browser).
>
> Verifiziert per Curl: ungültiges Token → 401; gültiges Token → 200 + Token
> im JSON-Body; `/api/v1/session` mit Cookie → authentifiziert. ✅
> Browser-Test (echter Discord-Login): ✅ erfolgreich.
>
>
> **Live-Test (2026-12-22, echte `.env` mit OAuth2-Credentials):**
> - `GET /auth/login` → **303** auf `discord.com/api/oauth2/authorize` mit korrektem
>   `client_id`, `redirect_uri`, `scope=identify`, 64-Zeichen-State; `oauth_state`-
>   Cookie (HttpOnly) gesetzt ✅
> - `GET /auth/callback` mit **falschem state** → **403** (CSRF-Schutz greift) ✅
> - `GET /auth/callback` mit **passendem state** + Test-Code → **401** mit
>   Discord-Antwort `invalid_grant` (Token-Exchange läuft bis Discord, Test-Code
>   ist naturlich ungültig) ✅
> - `healthz` = 200 · `/dashboard` unauthentifiziert = 401 ✅
> - Gates: `cargo test` 29/29 · `clippy -D warnings` sauber · `fmt` sauber · Build ok
>
> **Frontend-Grundgerüst (2026-12-22, zweiter Block):**
> - `dashboard/`: React 18 + TypeScript + Vite (Dark Mode, Sidebar-Layout, Login-Screen)
> - `GET /api/v1/session`: gibt User-Info für eingeloggte Sessions zurück (401 sonst)
> - `api::app_router`: serviert `dashboard/dist` als SPA-Fallback (Deep-Links → index.html)
> - Fehlermeldung bei fehlendem `code` zeigt jetzt Discords `error`-Parameter (Diagnose)
> - Gates: `cargo test` 31/31 · clippy/fmt sauber · `npm run build` ok ·
>   Live: `/` = SPA (200), `/einstellungen` = SPA-Fallback (200), `/api/v1/session` = 401 ✅
>
> **Hinweis zum „missing code"-Test:** Der Nutzer öffnete `/auth/callback` ohne
> Discord-Redirect (bzw. Discord meldete einen Fehler). Der neue Fehler-Text
> („missing code (discord error: …)") zeigt künftig die exakte Discord-Ursache.
> Der echte Login-Start muss immer über `/auth/login` erfolgen.

> **Serververwaltung & RBAC-Verdrahtung (2026-12-23, dritter Block):**
> - Bot: `GuildCreate`-Event registriert jede Guild als **inaktiv**
>   (`enabled=0`, Spec §3: keine Auto-Aktivierung); Name via Migration
>   `0002_server_name.sql` in der `server`-Tabelle gespeichert.
> - Neue API (`crates/api/src/servers.rs`):
>   - `GET /api/v1/servers` – Owner sieht alle, andere nur **aktive** Server
>     mit eigener Dashboard-Rolle (strikte Multi-Guild-Trennung, Spec §3/§7)
>   - `GET /api/v1/servers/{guild_id}` – RBAC-geprüft (Owner-Bypass oder Rolle)
>   - `POST /api/v1/servers/{guild_id}/enable` + `/disable` – **nur Bot-Owner**
>     (`BOT_OWNER_IDS`), sonst 403
> - RBAC: neuer Baustein `rbac::has_guild_role` (Guild-Zugangsschwelle);
>   Route-Level-Enforcement erstmals aktiv (Server-Routen).
> - Frontend: „Server"-Tab mit Übersichtstabelle (Name, Status-Badge, Sprache,
>   Freischaltung), Enable/Disable-Buttons nur für Owner (`ServersView.tsx`).
> - Gates: `cargo test` **34/34** · clippy `-D warnings` sauber · fmt sauber ·
>   `npm run build` ok · Live: `healthz`=200, `/api/v1/servers` ohne Login=401,
>   2 Guilds nach Bot-Start registriert („Overlime test server",
>   „Server von Overtime", je `enabled=0`) ✅
> - Browser-Verifikation (Projektgeber, 2026-12-23): Server-Tab zeigt beide
>   Server mit „Inaktiv"-Badge, Sprache DE, Owner-Aktion „Freischalten" ✅

## Erledigt

### 1. Discord OAuth2 (Authorization-Code-Flow)

- `GET /auth/login` – erzeugt 256-Bit-State-Token (CSRF-Schutz), setzt
  `oauth_state`-Cookie (HttpOnly, SameSite=Lax, 10 min), leitet zu Discord um.
- `GET /auth/callback` – validiert State gegen Cookie, tauscht Code gegen
  Access Token, holt Nutzerprofil (`/users/@me`), Upsert in `dashboard_user`,
  erzeugt Session, setzt `session`-Cookie (HttpOnly, SameSite=Strict, 12 h),
  Redirect auf `/dashboard`.
- Redirect-URI: konfigurierbar via `OAUTH2_REDIRECT_URI` (oder aus Request
  abgeleitet); muss exakt mit der Discord-App-Einstellung übereinstimmen.
- `COOKIE_SECURE` schaltet das `Secure`-Flag für LAN-HTTP-Betrieb.

### 2. Session-Verwaltung

- Session-Token (UUIDv4) wird **nur als SHA-256-Hash** in der `session`-Tabelle
  gespeichert (Klartext nur im Cookie).
- Validierung: unbekannt / widerrufen (`revoked_at`) / abgelaufen → 401.
- `Session`-Extractor (Axum `FromRequestParts`) für geschützte Routen;
  Handler erhalten die Dashboard-User-ID typsicher.

### 3. RBAC-Baustein

- `rbac::has_permission(pool, user_id, guild_id, permission_key)` –
  Guild-isolierte Permission-Abfrage über `dashboard_user_role` →
  `dashboard_role_permission` (Spec §7: granular, guild-gebunden).
- Bot-Owner-Bypass (Spec §7: globaler Besitzer) wird in einer höheren Schicht
  erzwungen (`Config::bot_owner_ids`), nicht als DB-Rolle.
- 4 Integrationstests gegen In-Memory-SQLite (inkl. Cross-Guild-Ablehnung).

### 4. Routen

| Route | Schutz | Status |
|---|---|---|
| `GET /healthz` | öffentlich | ✅ 200 |
| `GET /api/v1/health` | öffentlich | ✅ 200 (DB-Check) |
| `GET /auth/login` | öffentlich | ✅ 503 ohne OAuth-Config |
| `GET /auth/callback` | öffentlich (State-Check) | ✅ 400 ohne Parameter |
| `GET /dashboard` | Session nötig | ✅ 401 ohne/g.mit gültiger Session |

## Tests & Verifikation

- `cargo test`: **26/26 grün** (u. a. 6 neue API-Routen-Tests, 4 RBAC-Tests,
  3 Auth-Helper-Tests)
- `cargo clippy --all-targets -D warnings`: ✅ sauber
- `cargo fmt --check`: ✅ sauber
- Live-Smoke-Test gegen laufenden Bot: alle 5 Statuscodes wie Tabelle oben ✅

## Offene Punkte (Rest Phase 3)

1. ~~**React-Dashboard**:~~ ✅ erledigt (Login-Screen, Dashboard, Server-Tab)
2. ~~**RBAC-Verdrahtung**:~~ ✅ erledigt – erste erzwungene Routen:
   Server-Liste/-Detail (Guild-Isolation) + Owner-only Enable/Disable
3. **TOTP-2FA** (optional, Spec §8): Schema (`totp_secret_encrypted`,
   `totp_enabled`) steht; Implementierung folgt.
4. **Session-Cleanup-Worker**: abgelaufene Sessions periodisch löschen
   (Workers-Crate, Phase 7 thematisch) – bis dahin harmlos, da Validierung
   `expires_at` prüft.
5. **Echte Client-IP** in `session.ip` (aktuell Placeholder `127.0.0.1`).
6. **Benutzer-/Teamverwaltung im Dashboard**: Rollen und Berechtigungen
   können aktuell nur direkt in der DB vergeben – UI-Verwaltung folgt
   (thematisch mit Phase 3c oder Phase 7).

## Bekannte Einschränkungen

- Ohne `OAUTH2_CLIENT_ID`/`SECRET` in `.env` antwortet `/auth/login` mit 503
  (erwartetes Verhalten, im Log als WARN sichtbar).
- Der vollständige OAuth2-Flow (echter Discord-Login) ist erst testbar, wenn
  die App-Credentials eingetragen und die Redirect-URI in der Discord-App
  hinterlegt ist (`http://<host>:8080/auth/callback`).
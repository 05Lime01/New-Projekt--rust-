# Phase 4: Moderation und Sicherheit – Zwischenbericht (Basis-Commands)

**Status:** 🟡 In Arbeit (Teil 1 von 2 umgesetzt)
**Datum:** 2026-12-23
**Vorherige Phase:** Phase 3 – ✅ ABGENOMMEN

## Umgesetzt (Teil 1: Moderations-Basis)

### 1. Domain-Kern (`crates/core/` → Crate `domain`)

⚠️ **Umbenennung:** Workspace-Crate `core` → `domain` (Kollision mit dem
Rust-Standard-`core`, broke Macro-Expansion in `tokio::test`).

Neu: `domain::moderation` mit guild-isolierten DB-Operationen:
- `is_guild_enabled()` – Commands verweigern inaktive Server (Spec §3)
- `record_case()` – legt `mod_case` an (Transaktion); `warn` erzeugt zusätzlich
  die verknüpfte `warn`-Zeile
- `list_warnings()` / `count_active_warnings()`

**6 Unit-Tests** (InMemory-SQLite): Guild-Enabled, Warn-Verknüpfung,
Guild-Isolation, Aktiv-Flag.

### 2. Slash-Commands (`crates/bot/src/moderation.rs`)

| Command | Discord-Permission | Aktion |
|---|---|---|
| `/ban` | BAN_MEMBERS | Bannen + Fall + Mod-Log |
| `/kick` | KICK_MEMBERS | Kicken + Fall + Mod-Log |
| `/timeout` | MODERATE_MEMBERS | Timeout (Minuten, ≤28 Tage) + Ablaufdatum |
| `/warn` | MODERATE_MEMBERS | Verwarnung + aktive Warnzahl |
| `/warns` | MODERATE_MEMBERS | Verwarnungsliste anzeigen |
| `/note` | MODERATE_MEMBERS | Interne Notiz (kein Action) |

Alle Commands: `guild_only`, DE/EN-Descriptions, Berechtigungs-Check über
Cached Member-Permissions, Server-Aktivierungs-Check, `mod_log`-Eintrag mit
JSON-Details, strukturiertes `info!`-Logging.

## Verifikation

| Gate | Ergebnis |
|---|---|
| `cargo test` | ✅ 40/40 |
| `cargo clippy --all-targets -D warnings` | ✅ sauber |
| `cargo fmt --check` | ✅ sauber |
| Bot-Neustart | ✅ läuft, 2 Server registriert, `healthz` 200 |
| Browser-Test „Freischalten" | ✅ **verifiziert vom Owner** (2026-12-23) |

### Gefixt während des Browser-Tests
- **Snowflake-Präzisions-Bug:** Discord-IDs (z. B. `1412066966780514417`)
  überschreiten `Number.MAX_SAFE_INTEGER` – JS rundete sie ab → 404 bei
  Enable/Disable. Fix: `guild_id` wird Backend **und** Frontend jetzt als
  **String** übertragen (Standard für Snowflakes).

## ✅ Teil 2: Auto-Moderation & Sicherheit (implementiert, 2026-12-23)

### Domain (crates/core/src/security.rs)
- `security_config` (Tabelle aus 0001_init.sql) wird pro Server gelesen/
  geschrieben (`load_config`, `save_config`)
- Whitelist-Verwaltung (`add_to_whitelist`, `remove_from_whitelist`,
  `is_whitelisted`, `list_whitelist`)
- `security_event`-Protokollierung + Server-Lockdown-Flag (`set_lockdown`)

### Bot-Event-Handler (crates/bot/src/security.rs)
- **Anti-Spam:** Sliding-Window pro (Guild, Nutzer) – mehr als
  `antispam_max_msgs` Nachrichten in `antispam_interval_s` Sekunden
  löst die Auto-Aktion aus
- **Anti-Link/Phishing:** URL-Host-Extraktion, Whitelist-Abgleich
  (Subdomain-Match), Phishing-Muster-Liste (discord-gift, free-nitro, …)
- **Anti-Raid:** Join-Rate pro Stunde (`max_joins_per_hour`) →
  automatischer Lockdown + Auto-Aktion
- **Account-Alter:** Snowflake-basierte Altersberechnung,
  `min_account_age_days` als Schwelle
- **Bot-Erkennung:** Bot-Joins werden geloggt
- **Auto-Aktionen:** `warn` / `timeout` (10 Min.) / `kick` / `ban` /
  `none` – konfiguriert pro Server
- In-Memory-`SecurityState` für Zählfenster; Fehler brechen den Gateway
  nie ab (werden geloggt)

### Neue Slash-Commands (Owner/Bots verwalten)
- `/whitelist add|remove|list` – Nutzer von Auto-Aktionen ausnehmen
- `/lockdown <activate> [reason]` – manueller Raid-Reaktions-Modus

### REST-API (crates/api/src/security.rs)
- `GET /api/v1/servers/{id}/security` – Konfiguration lesen
- `PUT /api/v1/servers/{id}/security` – Konfiguration ändern
  (Validierung: autoaction-Werte, Bereichsgrenzen; RBAC via `ensure_access`)
- `GET /api/v1/servers/{id}/security/events` – Sicherheits-Ereignisse

### Tests & Gates
| Check | Ergebnis |
|---|---|
| `cargo test` (gesamt) | ✅ 53/53 (inkl. 3 neue Security-API-Tests) |
| `cargo clippy -D warnings` | ✅ sauber |
| Bot-Neustart | ✅ PID stabil, `healthz` 200 |
| `/api/v1/.../security` ohne Login | ✅ 401 |

### Offen
- Dashboard-UI für Sicherheits-Einstellungen (API steht)
- Mod-Log-UI im Dashboard

- Automatische Moderation (Regel-Konfiguration pro Server)
- Anti-Spam / Anti-Raid (Event-Handler: MessageCreate, GuildMemberAdd)
- Anti-Link/Phishing-Schutz, Whitelist
- Account-Alter-Prüfung, Bot-/Verdächtigten-Erkennung, Join-Rate
- Auto-Massnahmen (Timeout/Ban nach Regelüberschreitung)
- Dashboard-Mod-Logs-UI (Phase-3-Grundgerüst vorhanden)

## Bekannte Einschränkungen

- Commands werden global registriert (Discord-Propagation dauert bis ~1 h;
  für schnellen Test ggf. auf Guild-Registrierung umstellen)
- Timeout-Commands brauchen `MODERATE_MEMBERS`; Bot-Rolle muss darüber sein

## Nächster Schritt

Dashboard-UI für Sicherheitskonfiguration + Phase-4-Freigabe durch Owner.
## Teil 3: Dashboard-UI für Sicherheit & Moderation (2026-12-23)

### Backend
- `GET /api/v1/servers/{guild_id}/security/events` – letzte 100 Sicherheitsereignisse (RBAC via `ensure_access`)
- `GET /api/v1/servers/{guild_id}/moderation/cases` – letzte 100 Moderationsfälle (RBAC)
- 2 neue Integrationstests: Guild-Isolation der Listen + Auth-Pflicht

### Frontend (`dashboard/src/SecurityView.tsx`)
- Neuer Sidebar-Tab „Sicherheit“
- Serverauswahl (nur zugriffsberechtigte Server)
-editierbare Sicherheitseinstellungen: Anti-Spam (aktiv/an, max. Msgs, Intervall), Anti-Raid (aktiv/an, Beitritte/h), Mindest-Accountalter, Auto-Aktion (warn/timeout/kick/ban/none), Link-Whitelist (Chip-Verwaltung)
- Log-Bereich mit Umschalter: Sicherheitsereignisse | Moderationsfälle
- CSS-Ergänzungen: `.form-grid`, `.chips`, `.row`, `.select`, `.input`, `button.secondary`

### Verifikation
- `cargo test`: 55/55 grün · `clippy -D warnings`: sauber · `fmt`: sauber
- `npx tsc --noEmit`: sauber · `npm run build`: ok
- Live: `healthz` 200 · beide neuen Endpunkte ohne Login 401 · Bot läuft

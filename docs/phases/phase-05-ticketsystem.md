# Phase 5 – Ticketsystem

**Status:** Abgeschlossen und live verifiziert – 2026-12-23

**Browser-Verifikation (2026-12-23):**
- `/ticket-open` → privater Kanal `ticket-<betreff>` erstellt ✅
- `/ticket-close` → Ticket geschlossen, Auto-Transkript erzeugt,
  Kanal nach 5 s gelöscht ✅

## Umfang dieser Phase (Teil 1)

### Domain-Crate (`crates/core/src/tickets.rs`)
Guild-isolierte Ticket-Business-Logik, jede Funktion nimmt `guild_id` und
berührt niemals Zeilen anderer Server (Spec §3):

- `next_ticket_number` – fortlaufende Ticketnummer **pro Server**
- `create_ticket`, `get_ticket`, `list_tickets` (mit Kategorie-Name-Join)
- `claim_ticket` (nur wenn open), `close_ticket` (kein Doppel-Close)
- `set_priority`, `rate_ticket` (nur geschlossene Tickets, 1–5)
- `add_note` / `list_notes` – interne Team-Notizen
- `escalate_ticket` – Eskalation (Spec §5)
- `save_transcript` / `latest_transcript` – Markdown-Transkripte
- `ticket_stats` – Zähler pro Status + Ø-Bewertung

**16/16 Domain-Tests grün**, u. a.Guild-Isolation, pro-Server-Ticketnummern,
Claim/Close/Bewertungs-Lifecycle, Transkript-Roundtrip, Eskalation mit Team.

### Bot-Crate (`crates/bot/src/tickets.rs`)
8 neue Slash-Commands (DE/EN-Beschreibungen, `guild_only`, aktivierter
Server erforderlich):

| Command | Funktion |
|---|---|
| `/ticket-open` | privater Kanal (nur Ersteller + Bot), 1 offenes Ticket pro Nutzer |
| `/ticket-claim` | Ticket übernehmen |
| `/ticket-close` | schließen |
| `/ticket-priority` | Priorität setzen (niedrig/mittel/hoch/dringend) |
| `/ticket-note` | interne Team-Notiz |
| `/ticket-escalate` | Eskalation mit Grund |
| `/ticket-rate` | Bewertung 1–5 Sterne (+Kommentar), nur geschlossen |
| `/ticket-transcript` | Markdown-Transkript generieren und speichern |

Kategorie-Handling: erste Kategorie wird automatisch angelegt („Support")
und mit dem ersten echten Ticketkanal verknüpft.

### Datenbank-Fix (`migrations/0003_fix_ticket_escalation_fk.sql`)
**Wichtiger Befund:** Migration 0001 referenzierte eine nicht existierende
Tabelle `guild(id)` – die Guild-Tabelle heißt `server`. Da SQLite-FKs pro
Verbindung erzwungen werden, wäre **jede** Eskalations-INSERT fehlgeschlagen.
Fix: Tabelle wird mit korrektem FK (`REFERENCES server(guild_id)`) neu
gebaut, Daten bleiben erhalten. Auf der Live-DB angewendet und verifiziert
(`_sqlx_migrations` Version 3, FK-Text geprüft, DB-Backup vorab unter
`/tmp/db-backup-pre5.db`).

## Verifikation

| Check | Ergebnis |
|---|---|
| `cargo test` (gesamt) | ✅ **60/60** |
| `cargo clippy --all-targets -D warnings` | ✅ 0 Fehler |
| `cargo fmt` | ✅ |
| Bot-Neustart | ✅ läuft, Gateway verbunden, 0 Fehler im Log |
| Command-Registrierung | ✅ (Name-Konflikt `note` behoben via `rename = "ticket-*"`) |
| Migration 0003 | ✅ angewendet, FK korrekt |

## Offene Punkte (Teil 2, folgt)

- Dashboard-Verwaltung für Tickets (Spec §5 „Verwaltung über das Dashboard"):
  API-Endpunkte + React-Ansicht (Liste, Details, Notizen, Statistiken)
- Ticket-Teams: Management-Commands/UI (`ticket_team`-Schema steht bereits)
- Automatisches Schliessen (Auto-Close via `auto_close_hours` der Kategorie)
- HTML-Transkript-Download (Schema unterstützt `format`)

## Bekannte Einschränkungen

- Transkript enthält nur die letzten 100 Nachrichten (Discord-API-Limit pro Request);
  vollständige Historie wäre ein Multi-Request-Pagination-Thema für Teil 2.
- Prioritäts-Eingabe ist freitextbasiert mit DE/EN-Aliassen; ein
  Select-Menü (Interactive Component) folgt in Teil 2.

---

## Teil 2: Dashboard-Anbindung (2026-12-24)

### Neuer Inhalt

**REST-API** (`crates/api/src/tickets.rs`):
- `GET /api/v1/servers/{guild_id}/tickets?status=&limit=` — Ticketliste (neueste
  zuerst) mit optionalem Statusfilter (`open`/`claimed`/`closed`) und Statistikblock
  (offen/bearbeitet/geschlossen/Ø-Bewertung)
- `GET /api/v1/servers/{guild_id}/tickets/{ticket_id}` — Detailansicht mit
  internen Notizen und Eskalationen
- Beide Routen RBAC-geschützt über `ensure_access` (Owner-Bypass; sonst
  Dashboard-Rolle im jeweiligen Guild; Guild-Isolation, Spec §3)

**Frontend** (`dashboard/src/TicketsView.tsx`, Tab „Tickets"):
- Serverauswahl + Statusfilter + Statistik-Kacheln
- Ticketsitz-Tabelle (Nummer, Betreff, Kategorie, Status-Badges,
  Prioritäts-Badges, Bewertung), Zeilenauswahl öffnet Detailansicht
- Detail: Metadaten, interne Team-Notizen, Eskalationshistorie
- CSS-Ergänzungen (Toolbar, Split-Layout, Tabellen, Badge-Varianten),
  responsiv (Grid kollabiert unter 900 px)
- Typisierte API-Client-Funktionen (`getTickets`, `getTicketDetail`)

### Verifikation

- `cargo test`: 60/60 grün (Domain 16, API 27, Bot 6, Shared 8, DB 2, Workers 1)
- `cargo clippy --all-targets -- -D warnings`: sauber
- `cargo fmt`: sauber
- `npx tsc --noEmit`: 0 Fehler · `npm run build`: erfolgreich
- Live: `healthz` 200 · Bot läuft, Guilds registriert
- Live: `/api/v1/servers/{id}/tickets` ohne Login → 401 ✅

### Offene Punkte (Teil 2.1, optional)

- Ticket-Aktionen aus dem Dashboard heraus (claim/close via UI) – aktuell nur per Slash-Command
- Team-Management-UI (Schema `ticket_team` vorhanden, keine Verwaltungsoberfläche)
- HTML-Transkript-Download-Endpoint (Spalte `format` im Schema vorbereitet)
---

## Nachtrag: TempVoice-System (Phase 6.2/6.3, 2026-12-26)

Neben dem Ticketsystem wurde das vollständige TempVoice-System umgesetzt und
browser-/discord-seitig verifiziert:

- **Join-to-Create**: Trigger-Kanäle (`voice_trigger_channel` + Legacy
  `voice_channel_config`), automatisches Erstellen privater Temp-Kanäle,
  Auto-Löschung leerer Kanäle nach konfigurierbarer Verzögerung
- **Control-Panel** (`/tvpanel`, `crates/bot/src/panel.rs`): Buttons + Modals
  für Umbenennen, Limit, Sperren, Verstecken, Stumm/Taub (alle), Besitzer-
  übertragung, Einladen, Blacklist/Entblacken, Löschen
- **Sicherheit**: serverseitige Owner-Prüfung bei jeder Interaktion,
  Blacklist-Schutz beim Einladen, Audit-Log (`voice_log`)
- **Domain** (`crates/core/src/tempvoice.rs`): Presets, Blacklist, Logs,
  Statistiken – 16+ Unit-Tests mit Guild-Isolation

Verifikation: 75/75 Tests grün · clippy/fmt sauber · Bot stabil ·
User-Test: Panel-Funktionen in Discord bestätigt (2026-12-26).

---

## Nachtrag: TempVoice-Dashboard-Integration (2026-12-26)

Das TempVoice-System wurde vollständig in das Web-Dashboard integriert
(Auftrag «TempVoice in das Webpanel», danach Phase 7).

### Neue REST-API (`crates/api/src/tempvoice.rs`)

| Route | Methode | Funktion |
|---|---|---|
| `/api/v1/servers/{guild_id}/tempvoice` | GET / PUT | Einstellungen lesen/schreiben (validiert: Template 1–100, Limit 0–99, Delays 0–3600) |
| `/api/v1/servers/{guild_id}/tempvoice/triggers` | GET / POST | Join-to-Create-Kanäle auflisten / hinzufügen (+ Presets im GET) |
| `/api/v1/servers/{guild_id}/tempvoice/triggers/{channel_id}` | DELETE | Trigger entfernen |
| `/api/v1/servers/{guild_id}/tempvoice/presets` | POST | Eigene Preset erstellen |
| `/api/v1/servers/{guild_id}/tempvoice/presets/{preset_id}` | DELETE | Preset löschen (Built-ins geschützt) |
| `/api/v1/servers/{guild_id}/tempvoice/logs` | GET | Audit-Protokoll (100 neueste) |
| `/api/v1/servers/{guild_id}/tempvoice/stats` | GET | Statistik + aktivste Benutzer |

Alle Routen: RBAC über `ensure_access` (Owner-Bypass, Dashboard-Rolle, strikte
Guild-Isolation, Spec §3). Snowflakes als JSON-String (JS-Safe-Integer).

### Frontend

- Neuer Sidebar-Tab **TempVoice** (`dashboard/src/TempVoiceView.tsx`, 567 Zeilen)
- Sektionen: Übersicht (Statistik-Kacheln), Konfiguration (alle Einstellungen
  inkl. AFK/Cooldown/Löschverzögerung), Join-to-Create (Kanal-ID hinzufügen/
  entfernen), Presets (System + eigene erstellen/löschen), Protokoll
- API-Client in `api.ts` typisiert; CSS-Klassen `.tabs/.tab/.button/.list/
  .form-row/.mono` ergänzt

### Verifikation

- `cargo test`: 82/82 grün (7 neue API-Tests: Defaults/Validierung,
  Guild-Isolation, Snowflake-String, RBAC 401/403/404)
- `clippy -D warnings` / `fmt`: sauber · `tsc --noEmit` / `npm run build`: sauber
- Live: alle 7 Routen ohne Login → 401, SPA 200, Bundle enthält TempVoiceView
- Bot neu gestartet, DB-Backup vorher: `/tmp/db-backup-pre-tempvoice-dash.db`

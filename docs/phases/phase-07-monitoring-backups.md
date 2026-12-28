# Phase 7: Monitoring, Backups & Benachrichtigungen

**Status:** Implementiert & verifiziert (2026-12-26)
**Referenz:** Master-Spezifikation §10 (Logging/Monitoring), §11 (Backups), §12 (Benachrichtigungen)

## 1. Monitoring

### Runtime-Metriken (crates/shared/src/metrics.rs)
Bot und HTTP-API laufen im selben Prozess; ein paar Atomik-Werte genügen:
- set_bot_connected() wird im Bot-Setup aufgerufen, bot_connected_at() meldet den Zustand
- process_uptime_s() liefert die annähernde Prozess-Laufzeit

### Systemstatus-Endpoint (crates/api/src/system.rs)
GET /api/v1/system/status (jeder angemeldete Nutzer):
- Version, Uptime, Bot-Verbindung, DB-Status (SELECT 1)
- Server-Anzahl, Fehler-Events der letzten 24 h
- RAM (aus /proc/meminfo), CPU-Last 1m (/proc/loadavg)

## 2. System-Protokoll & Benachrichtigungen

### Migration 0006 (system_event-Tabelle)
level (info|warn|error|critical), source, message, details, guild_id
(optional), created_at + Indizes.

- GET /api/v1/system/events?level= (nur Bot-Owner, max. 500, newest-first)
- Interne log_event()-Funktion: Backup-Erfolg/Fehler und Restores werden als
  Dashboard-Benachrichtigung sichtbar (Spec §12: Backup-Probleme werden
  gemeldet; Fehler werden nie verschluckt).

## 3. Backup-System (Spec §11)

Die bestehende backup-Tabelle aus Migration 0001 wird wiederverwendet
(sha256, backup_type, status, error) – keine doppelte Implementierung.

| Endpoint | Funktion |
|---|---|
| POST /api/v1/system/backups | Manuelles Backup (Owner): WAL-Checkpoint, Datei-Kopie nach backups/, SHA-256 |
| GET /api/v1/system/backups | Liste (Owner) |
| DELETE /api/v1/system/backups/{id} | Löschen (Owner, Pfad-Traversal-Schutz) |
| POST /api/v1/system/backups/{id}/restore | Restore mit confirm=true: Integritätsprüfung (SHA-256), dann Sicherheitsbackup des Ist-Zustands, dann Ersetzen, kritischer Event + Neustart-Hinweis |

- Automatik-Worker (spawn_backup_worker, im Server-Main gestartet):
  stündliche Prüfung, Backup wenn das letzte automatische älter als 7 Tage
  ist; Retention 12 (ADR 12); Fehler werden als kritischer System-Event
  protokolliert.
- Wiederherstellung überschreibt niemals unkontrolliert (Spec §11 erfüllt).

## 4. Verifikation

- cargo test: 88/88 grün (5 neue System-Tests: Status/Auth, Events
  Owner-only + Level-Filter, Backups Owner-only, Backup-Erstellung mit
  Checksummen-Abgleich, DB-URL-Parsing; plus 1 Metrics-Test)
- clippy -D warnings / cargo fmt: sauber
- tsc --noEmit / npm run build: sauber
- Live: Migration 0006 angewendet (system_event vorhanden, backup aus 0001
  wiederverwendet), System-Endpoints ohne Login → 401, Bot läuft,
  healthz 200
- DB-Backup vor dem Update: /tmp/db-backup-pre-phase7.db

## 5. Frontend

Neuer Sidebar-Tab „System & Monitoring" (dashboard/src/SystemView.tsx):
- Status-Kacheln (Bot, Datenbank, Uptime, RAM, CPU, Server, Fehler 24h,
  Version) mit 15-Sekunden-Polling
- System-Protokoll mit Stufen-Filter (Alle/Info/Warn/Fehler/Kritisch)
- Backup-Verwaltung: „Jetzt sichern", Liste (Datei, Größe, Typ),
  Wiederherstellen (mit Bestätigungsdialog + Warnung), Löschen

## 6. Phase 7.2 (Nachtrag, abgeschlossen): Wartungsmodus

- **API:** `POST /api/v1/servers/{guild_id}/maintenance` mit Body
  `{"maintenance": true|false}` – nur Bot-Owner, schreibt zusätzlich ein
  `system_event` (Quelle `maintenance`) für das System-Protokoll.
- **Bot-Reaktion:** `domain::moderation::is_guild_enabled` wertet jetzt
  auch `maintenance_mode` aus → **alle** Command-Einstiegspunkte
  (Moderation, Tickets, Community, Voice, Security-Automation) sind
  zentral gesperrt. Moderation/Tickets/Voice antworten Nutzern mit einer
  klaren Wartungsmodus-Meldung (`is_guild_maintenance` läuft vor dem
  Enabled-Check).
- **Dashboard:** Serverübersicht hat jetzt einen Owner-Button
  „Wartungsmodus"/„Wartung beenden" plus rotes „Wartung"-Badge.
- **Bugfix (beim Neustart entdeckt):** `db_file_from_url` verstand nur
  `sqlite:path`, die `.env` nutzt aber `sqlite://data/discord-bot.db` →
  automatische Backups scheiterten mit „database file not found".
  Parser akzeptiert jetzt beide Schreibweisen (inkl. `:memory:`-Ausschluss)
  + Test. Verifiziert: automatisches Backup beim Start erfolgreich.

Tests: 91/91 grün (3 neue Maintenance-Endpoint-Tests, erweiterter
URL-Parser-Test). Live verifiziert: `healthz` 200, unauthentifizierter
Maintenance-Aufruf = 401, Bundle enthält den Schalter.

## 7. Offene Punkte / Hinweise

- Benachrichtigungen sind aktuell Dashboard-intern (system_event). Discord-
  Benachrichtigungen (Spec §12) können als Nachtrag auf das
  Benachrichtigungs-Modul gesetzt werden.
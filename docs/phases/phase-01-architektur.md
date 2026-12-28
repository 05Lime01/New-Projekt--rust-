# Phase-1-Bericht: Analyse und Architektur

> Datum: 2026-12-21 · Status: ✅ ABGENOMMEN (2026-12-22, inkl. aller 7 Clarifications)
> Keine produktiven Dateien geändert – nur Dokumentation.
>
> **Nachtrag (Phase 2):** Die in diesem Bericht genannten PostgreSQL-Annahmen
> (Stack-Zeile, Risiken 1/3, nächster Schritt 1) wurden später gekündigt:
> Das Projekt nutzt **SQLite** (siehe `docs/database.md` und ADR 10 in
> `docs/architecture.md`). Der Bericht bleibt als historischer Stand erhalten.

## Ergebnisse

- `docs/architecture.md` – Gesamtarchitektur, Workspace-Layout, Datenflüsse, Shutdown, Konfiguration, ADRs.
- `docs/database.md` – vollständiger Datenbankentwurf (aktuell ~40 Tabellen in 7 Domänen, inkl. `ticket_escalation`).
- `docs/security.md` – Sicherheitskonzept (OAuth2-Flow, TOTP, RBAC, CSRF/XSS/SQLi, AES-GCM, Rate-Limits, Audit).
- `docs/specification.md` – Master-Spezifikation als Referenzdokument abgelegt.

**Aktueller Stand (Nachtrag 2):** Phase-1-Deliverables sind vollständig; das Grundsystem aus Phase 2 ist bereits umgesetzt und läuft (Bot verbunden, 43 Tabellen migriert, HTTP-Server auf :8080).

## Machbarkeit mit dem vorgegebenen Stack

Alle Anforderungen sind mit Rust + Tokio + Serenity/Poise + Axum + PostgreSQL/SQLx + React/Vite sinnvoll umsetzbar.
Besonders gut passt: Poise (Commands) + Serenity (Components) ergänzen sich; tracing-Layer → WebSocket-Stream ist ein bewährtes Muster; `sysinfo` liefert die geforderten Metriken.
**Redis wurde bewusst nicht eingesetzt** (kein konkreter Nutzen bei Monolith + PostgreSQL; Architektur hält die Option offen).

## Modulübersicht (Kurzfassung)

| Crate | Inhalt |
|---|---|
| `shared` | Config, Error-Typen (thiserror), GuildScope, EventBus, Secret-Wrapper |
| `db` | PgPool, Migrationen, Repositories pro Domäne |
| `core` | Moderation, Sicherheit, Tickets, Community/XP, Backup, Monitoring, RBAC, Notifications |
| `bot` | Poise-Commands, Component-/Modal-Handler, Events (dünn über core) |
| `api` | Axum REST `/api/v1`, WebSocket, OAuth2, Sessions, API-Keys, utoipa |
| `workers` | Cron: Backups, Giveaways, Auto-Close, Aggregation |
| `server` | Binary: Startup-Koordination, Graceful Shutdown |

## 6. Entwicklungsplan mit Abhängigkeiten (Deliverable 6)

```
Phase 1 (Analyse/Architektur)  ──►  FREIGABE
   │
Phase 2 (Grundsystem)          ──►  FREIGABE
   │   Workspace-Crates, Config, DB+Migrationen, Bot-Verbindung, HTTP-Grundgerüst, systemd-Basis
   │
Phase 3 (Auth + Dashboard)     ──►  FREIGABE
   │   OAuth2 → Sessions → RBAC → React-Grundgerüst → Serververwaltung
   │   (benötigt: Phase 2 DB-Schema, ENCRYPTION_KEY)
   │
Phase 4 (Moderation+Sicherheit)──►  FREIGABE
   │   benötigt: Phase 3 RBAC (Command-Checks), mod-Tabellen aus 0001
   │
Phase 5 (Ticketsystem)         ──►  FREIGABE
   │   benötigt: Phase 3 RBAC/Teams, ticket_*-Tabellen; unabhängig von Phase 4
   │
Phase 6 (Community)            ──►  FREIGABE
   │   benötigt: Phase 3 Spracheinstellung, xp_*/giveaway/poll-Tabellen; unabhängig von 4/5
   │
Phase 7 (Monitoring+Backups)   ──►  FREIGABE
   │   benötigt: Phase 2 EventBus/Workers, notification-Tabellen
   │
Phase 8 (API+Keys+WS)          ──►  FREIGABE
   │   benötigt: Phase 3 Sessions/RBAC als Basis, api_key-Tabellen
   │
Phase 9 (QA)  →  Phase 10 (Installation, Doku, Abnahme)
```

Parallelierbarkeit: Phasen 4, 5 und 6 sind untereinander unabhängig (teilen nur RBAC aus Phase 3) und könnten in beliebiger Reihenfolge folgen. Kritischer Pfad: 2 → 3 → 8.

## 7. Technische Risiken (aktualisiert)

1. Rust-Toolchain und PostgreSQL sind auf dem Zielsystem noch nicht installiert (vor Phase 2 erledigen).
2. Serenity-/Poise-Versionskompatibilität muss vor Phase 2 fest verdrahtet werden (Poise 0.6.x ↔ serenity 0.12.x-Kandidat, bei Umsetzung verifizieren).
3. sqlx Compile-Time-Checks brauchen `.sqlx`-Offline-Modus oder Test-DB im Build.
4. Discord-API-Limits: Transkript-Paging, XP-Write-Bundling, Rate-Limits.
5. Anti-Raid/Anti-Spam-Heuristiken brauchen shard-/guild-aware Token-Buckets (Fehlklassifikationsrisiko).
6. Restore muss mehrstufig abgesichert sein (Dry-Run + explizite Bestätigung), sonst Datenverlustrisiko.

## Offene Anforderungen (Clarifications) – ✅ GELÖST (2026-12-22)

Alle 7 Punkte wurden vom Projektgeber bestätigt („alle wie vorgeschlagen") und als ADR 11–16 in `docs/architecture.md` festgehalten:

1. Bot-Besitzer: Discord-ID(s) via `BOT_OWNER_IDS` in `.env` (bereits gesetzt) ✅
2. 2FA: TOTP (Authenticator-App), optional pro Nutzer → **ADR 11** ✅
3. Backups: `backups/`, 12 Wochen-Retention automatisch, manuelle unbegrenzt → **ADR 12** ✅
4. Transkripte: Markdown + HTML → **ADR 13** ✅
5. Bot-Nachrichten: serverweite Spracheinstellung DE/EN → **ADR 14** ✅
6. Externe API-Konsumenten: keine bekannt, Design frei nach Spec §13 → **ADR 15** ✅
7. Integrationstests: temporäre SQLite-DB pro Test-Run → **ADR 16** ✅

## Komplexitätseinschätzung

Umfang: groß. Kritische Pfade: (a) RBAC + Guild-Isolation (quer), (b) Ticketsystem (State-Machine mit Teams), (c) Echtzeit-Sicherheitsmodule, (d) Backup/Restore. Der modulare Monolith mit 7 Crates beherrschbar; Microservices wären kontraproduktiv.

## Nächster Schritt (nach Freigabe): Phase 2 – Grundsystem

1. Rust-Toolchain + PostgreSQL installieren/prüfen.
2. Cargo-Workspace mit 7 Crates + `workspace.dependencies`.
3. `.env.example`, `.gitignore`, `rust-toolchain.toml`, clippy-Konfiguration.
4. `shared::config` + Error-Typen (Gerüst, ohne Business-Logik).
5. Erste sqlx-Migration `0001_init` aus `docs/database.md`.
6. Axum-Grundgerüst mit `/healthz`, statisches Frontend-Platzhalter.
7. Serenity/Poise-Verbindung (connect only, keine Commands).
8. systemd-Unit-Entwurf.
9. `cargo fmt --check`, `cargo clippy` (Deny-Warnings), erster Unit-Test.
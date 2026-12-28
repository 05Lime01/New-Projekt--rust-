# Multi-Guild Discord Bot mit Admin-Dashboard

Professioneller Discord-Bot (Rust) mit vollständigem Web-Dashboard
(React + Vite). Verwaltet mehrere Discord-Server gleichzeitig – jeder
Server mit eigenen Einstellungen, Modulen, Tickets und Berechtigungen.

## Features

- **Multi-Guild** – strikte Server-Trennung; neue Server werden erst vom
  Bot-Besitzer im Dashboard freigeschaltet
- **Moderation** – Ban/Kick/Timeout/Warnungen, Anti-Spam, Anti-Raid,
  Anti-Link/Phishing, Account-Alter-Prüfung, konfigurierbare Auto-Aktionen
- **Enterprise-Ticketsystem** – Kategorien, Claim, Teams, Prioritäten,
  Eskalationen, Notizen, automatische Transkripte beim Schließen
- **Community** – XP & Ranglisten, Giveaways, Umfragen, Rollenvergabe
- **TempVoice** – Join-to-Create-Sprachkanäle mit Control-Panel
- **Dashboard** – Dark Mode, OAuth2-Login (Discord), Live-Status,
  Backups, Wartungsmodus, System-Protokoll, API-Key-Verwaltung
- **Externe API** – versionierte REST-API + WebSocket, API-Keys mit
  Scopes und Guild-Bindung, Rate-Limiting

## Quickstart (Entwicklung)

```bash
# Voraussetzungen: Rust (rustup), Node.js >= 18
cp .env.example .env      # dann Token & IDs eintragen
cargo build
npm --prefix dashboard ci && npm --prefix dashboard run build
./target/debug/discord-bot
```

Dashboard: `http://localhost:8080/` · Health: `/healthz`

## Installation (Produktion, Ubuntu)

```bash
sudo ./scripts/install.sh          # prüft alles, baut, richtet systemd ein
sudo nano /etc/discord-bot/config.env
sudo systemctl start discord-bot
```

Details: [`docs/installation.md`](docs/installation.md)

## Dokumentation

| Thema | Dokument |
|---|---|
| Projektübersicht & Architektur | `docs/specification.md`, `docs/architecture.md` |
| Datenbankmodell & Migrationen | `docs/database.md` |
| Sicherheitskonzept | `docs/security.md` |
| Externe API & WebSocket | `docs/api.md` |
| Installation & Konfiguration | `docs/installation.md` |
| Betrieb: Backups, Wartung, Updates, Fehlerbehebung | `docs/operations.md` |
| Phasenberichte | `docs/phases/` |

## Projektstruktur

```
crates/
  bot/       # Discord-Befehle, Events, Control-Panels (poise/serenity)
  api/       # HTTP-Server: Dashboard-API, OAuth2, Backups, externe API
  core/      # Domänenlogik (guild-isolierte DB-Operationen, testbar)
  db/        # SQLite-Pool + Migrationen
  shared/    # Konfiguration, Fehler, Metriken
  server/    # Einstiegspunkt + Hintergrund-Worker
dashboard/   # React + Vite Frontend
migrations/  # SQL-Migrationen (0001 … 0006)
deploy/      # systemd-Unit
scripts/     # Installationsskript
docs/        # Gesamtdokumentation
```

## Lizenz / Nutzung

Internes Projekt; keine fest eingebauten Zugangsdaten. Alle Secrets
ausgehend über `.env` bzw. `/etc/discord-bot/config.env`.
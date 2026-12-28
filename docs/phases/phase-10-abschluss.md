# Phase 10: Abschluss – Installation, Dokumentation, Produktionsvorbereitung

Status: ✅ abgeschlossen

## 1. Installationsskript (`scripts/install.sh`)

Erfüllt Spezifikation §15 vollständig, idempotent (auch als Update-Weg):

1. **Voraussetzungsprüfung**: root, Rust/Cargo, Node.js ≥ 18, npm, systemd
2. **Dashboard-Build**: `npm ci` + `npm run build` (mit Check auf `dist/`)
3. **Release-Build** des Rust-Binaries
4. **Einrichtung**: Systembenutzer `discordbot` (no-shell), `/opt/discord-bot`
   (Binary + `backups/`), `/var/lib/discord-bot` (Daten), Berechtigungen
5. **Konfiguration**: `/etc/discord-bot/config.env` (chmod 600) aus Template
   – nur bei Erstinstallation, existiert sie nicht wird sie nie überschrieben
6. **systemd**: `deploy/bot.service` → `discord-bot.service`, enabled
7. Ausgabe der nächsten Schritte

Syntax via `bash -n` verifiziert, `chmod +x`.

## 2. Gesamtdokumentation

| Dokument | Inhalt |
|---|---|
| `README.md` | Projektübersicht, Features, Quickstart, Struktur, Doku-Index |
| `docs/installation.md` | Voraussetzungen, Installationsskript, Konfigurationstabelle, Discord-Portal-Schritte, Migrationen, systemd |
| `docs/operations.md` | Backups/Wiederherstellung (Integritätsprüfung + Sicherheitsbackup), Wartungsmodus, Update-Prozess, Fehlerbehebungs-Tabelle, Logs, Monitoring |
| `docs/api.md` | Externe API (Phase 8, inkl. Rate-Limit 429) |
| `docs/architecture.md` | Architektur + ADRs 1–16 |
| `docs/database.md`, `docs/security.md`, `docs/specification.md` | Modell, Sicherheit, Master-Spezifikation |
| `docs/phases/` | Phasenberichte 01–10 |

Damit sind alle Spec-§17-Punkte abgedeckt.

## 3. systemd-Härtung (`deploy/bot.service`)

Bestehende Unit geprüft und als produktionsreif bestätigt:
`NoNewPrivileges`, `PrivateTmp`, `ProtectSystem=strict`, `ProtectHome`,
beschränkte `ReadWritePaths`, eigener Systembenutzer, `Restart=on-failure`
(5 s), sauberes SIGTERM-Shutdown (30 s), `network-online.target`.

## 4. Produktionsvorbereitung

- **Release-Build** (`cargo build --release`) – das Installationsskript
  baut beim Deployment automatisch; Debug-Builds bleiben für Entwicklung
- Frontend-`dist` wird vom Binary ausgeliefert (ein Prozess, ein Port)
- Alle Secrets extern (`.env` / `config.env`), `.gitignore` schützt sie
- DB-Backups vor jedem Eingriff dieser Phase unter `/tmp/`
- Verifikations-Gates der letzten Phasen: 98/98 Tests, clippy/fmt sauber

## 5. Abschließende Abnahme-Checkliste (für den Betreiber)

- [ ] `DISCORD_TOKEN` + `BOT_OWNER_IDS` in `/etc/discord-bot/config.env`
- [ ] Redirect-URI in der Discord-App exakt eingetragen
- [ ] `sudo systemctl start discord-bot` + `journalctl -u discord-bot -f`
- [ ] Dashboard-Login, Server freischalten
- [ ] Test: `/ping`, Ticket öffnen/schließen, TempVoice, Poll
- [ ] Erst-Backup über Dashboard „Jetzt sichern"
- [ ] Optional: Wartungsmodus testen, API-Key erstellen + externe API
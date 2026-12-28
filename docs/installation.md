# Installation & Konfiguration

## Systemvoraussetzungen

| Komponente | Minimum | Zweck |
|---|---|---|
| Ubuntu (Desktop/Server) | 22.04 | Betriebssystem (Spec §14) |
| Rust (rustup) | stable | Backend-Build |
| Node.js | >= 18 | Dashboard-Frontend-Build |
| SQLite | (in sqlx eingebaut) | Datenbank – keine externe Instanz nötig |

**Hinweis:** Das Projekt nutzt bewusst **SQLite** statt PostgreSQL/Prisma
(begründeter ADR in `docs/architecture.md`). Das Datenmodell ist relational
mit Foreign Keys, Indizes und Constraints; der Embed-Betrieb passt zum
Single-Machine-Betrieb (Spec §14).

## Automatische Installation

```bash
git clone <repo> && cd <repo>
sudo ./scripts/install.sh
```

Das Skript (Spezifikation §15):

1. **Prüft Voraussetzungen** (root, cargo, node, npm, systemctl)
2. **Baut das Dashboard** (`npm ci` + `npm run build`)
3. **Baut das Rust-Binary** im Release-Profil
4. **Legt Benutzer/Verzeichnisse an**:
   - Benutzer `discordbot` (Systembenutzer, keine Shell)
   - `/opt/discord-bot` (Binary), `/var/lib/discord-bot` (Datenbank),
     `/opt/discord-bot/backups` (Backups)
5. **Legt Konfiguration an**: `/etc/discord-bot/config.env` (chmod 600)
6. **Richtet systemd ein**: `deploy/bot.service` → `discord-bot.service`,
   aktiviert Autostart

Danach Pflicht: `/etc/discord-bot/config.env` mit echten Werten füllen und
`sudo systemctl start discord-bot`.

## Konfiguration

Alle Werte in `/etc/discord-bot/config.env` (Produktion) bzw. `.env`
(Entwicklung). Vollständige Beispiele: `.env.example`.

| Variable | Pflicht | Bedeutung |
|---|---|---|
| `DATABASE_URL` | ✅ | `sqlite://data/discord-bot.db` (Entwicklung) bzw. `sqlite:///var/lib/discord-bot/discord-bot.db` (Produktion) |
| `DISCORD_TOKEN` | ✅ | Bot-Token aus dem Discord Developer Portal |
| `DASHBOARD_BIND` | – | Standard `0.0.0.0:8080` – **nur LAN!** (Spec §6) |
| `OAUTH2_CLIENT_ID` / `OAUTH2_CLIENT_SECRET` | für Login | Dashboard-Anmeldung via Discord OAuth2 |
| `OAUTH2_REDIRECT_URI` | – | Leer lassen → URI wird aus dem Request abgeleitet |
| `BOT_OWNER_IDS` | ✅ | Discord-ID(s) des Bot-Besitzers (Komma-getrennt) – globaler Zugriff |
| `COOKIE_SECURE` | – | `true` nur hinter TLS; LAN-HTTP: `false` |
| `ENCRYPTION_KEY` | – | AES-GCM-Schlüssel (`openssl rand -base64 32`) für ruhende Secrets |
| `LOG_LEVEL` | – | Standard `info` |

### Discord Developer Portal

1. App anlegen → Bot → Token kopieren
2. **OAuth2 → Redirects:** exakt `http://<host>:8080/auth/callback` eintragen
3. Bot ins Team-Server einladen (Scope `bot`)

Erst **nach** dem Beitritt erscheint der Server im Dashboard (Status
„Inaktiv") – der Bot-Besitzer schaltet ihn im Tab **Server** frei
(Spezifikation §3).

## Datenbankmigrationen

Migrationen laufen **automatisch** beim Start (einmalig, versioniert in
`_sqlx_migrations`). Manuell eingreifen ist nicht nötig und nicht empfohlen.
Bestehende Daten bleiben bei Migrationen erhalten (Additiv-Design;
Korrektur-Migrationen mit Datenerhalt, siehe `0003`).

## systemd-Dienst

`deploy/bot.service` – gehärtet:

- Eigener Systembenutzer, `NoNewPrivileges`, `PrivateTmp`,
  `ProtectSystem=strict`, `ProtectHome`
- `ReadWritePaths` nur für Binary-Verzeichnis/Backups/Daten
- `Restart=on-failure` (5 s), sauberes SIGTERM-Shutdown (30 s)
- Autostart via `WantedBy=multi-user.target`

Befehle:

```bash
sudo systemctl status discord-bot     # Zustand
sudo journalctl -u discord-bot -f     # Live-Log
sudo systemctl restart discord-bot    # Neustart
```
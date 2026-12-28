# Sicherheitskonzept

> Phase-1-Deliverable gemäß Master-Spezifikation §8 · Status: Freigabe ausstehend
> Ergänzt zu `docs/architecture.md` (Leitprinzip 3, 5 und ADRs 6, 8).

## 1. Authentifizierung

### Dashboard-Login (Discord OAuth2)

- Flow: Authorization Code Flow (Server-seitig, kein Implicit/PKCE-im-Browser nötig, da Backend den Code direkt gegen Discord tauscht).
- Server validiert `state`-Parameter (Anti-CSRF beim OAuth-Start, random 128-Bit, serverseitig in Session gebunden, Einmal-Verwendung, 10 min TTL).
- Nach erfolgreichem Token-Exchange: Upsert `dashboard_user`, Erzeugung einer Server-Session (`session`-Tabelle), Setzen eines `HttpOnly`+`Secure`+`SameSite=Strict`-Cookies mit einem random 256-Bit-Token (nur Hash der DB als Referenz, Klartext nur im Cookie).
- Session-Ablauf: 12 h absolute Lebensdauer, Sliding-Refresh auf 24 h, Widerruf jederzeit (`revoked_at`), Cleanup-Worker entfernt abgelaufene Sessions.

### Optionale 2FA (TOTP)

- Standardmäßig deaktiviert (`totp_enabled=0`). Aktivierung: QR-Code (otpauth-URI) + Pflicht-Bestätigung mit Code.
- Secret: 20 Bytes random, als AES-GCM-Ciphertext in `totp_secret_encrypted` (BLOB) gespeichert; Schlüssel aus `ENCRYPTION_KEY` (siehe §4).
- Login mit aktivierter 2FA: Stage 1 = OAuth, Stage 2 = TOTP-Check (3 Codes Fenster gegen Clock-Drift).
- Brute-Force-Schutz: max. 5 Fehlversuche/15 min pro Account + IP (In-Memory-Buckets).

### Bot-Besitzer

- `BOT_OWNER_IDS` (comma-separated Discord-IDs) aus Config ist die Wurzel des globalen Zugriffs.
- Beim Start wird für jede Owner-ID ein `bot_owner`-Row gesichert; Dashboard-Login mit Owner-ID umgeht alle Guild-Sperren (expliziter, separater Code-Pfad – niemals über „Role = Admin\" simuliert).

## 2. Autorisierung (RBAC)

- Granulare Permissions als `dashboard_permission.key` (z. B. `config.write`, `tickets.manage`, `mod.write`, `users.manage`, `backup.manage`, `security.manage`, `api_keys.manage`, `server.manage`).
- Rollen sind guild-gebunden (`dashboard_user_role.guild_id`); eine Rolle gewährt Rechte nur in dieser Guild.
- middleware-seitig: `require_permission(guild_scope, permission)` als Axum-Extractor/Middleware – kein Handler prüft Berechtigungen ad hoc.
- Guild-Isolation wird zusätzlich erzwungen, indem alle `core`-Services einen `GuildScope` (enthält `guild_id` + aktiven Nutzer) als ersten Parameter verlangen; Queries ohne Guild-Filter sind im Typsystem schwer expressbar.
-discord-Rollen: Command-Checks in Poise (`check`s) prüfen Discord-Rechte (z. B. `Permissions::BAN_MEMBERS`) zusätzlich zu den DB-Permissions (hybrides Modell, Spec §7).

## 3. Input-Validierung & Injection-Schutz

- **SQL-Injection:** ausschließlich sqlx-Prepared Statements; keine Formatierung von SQL-Strings mit Nutzerwerten. Compile-time checks (`.sqlx/`) als zusätzliche Gate.
- **XSS:** React escaped per Default; CSP-Header (`default-src 'self'`), kein `dangerouslySetInnerHTML` außer gerenderten Transkripten (dann DOMPurify, serverseitig escaped).
- **Validierung sämtlicher Eingaben:** serde-Deserialisierung mit validierenden Typen + explizite Feld-Limits (Längen, Ranges, Enums) in `shared`; unbekannte Felder werden abgelehnt (`deny_unknown_fields`).
- **Discord-IDs:** strikt als `u64`-Parsing; keine IDs aus User-Input ungeprüft in Queries.
- **Rate Limiting:** `tower_governor` global (z. B. 30 req/min/Session), strengere Limits für Login, 2FA, API-Key-Erzeugung; Bot-seitig Discord-Rate-Limits über Serenity-Handling.

## 4. Secrets & Verschlüsselung

- Konfig-Secrets (`DISCORD_TOKEN`, `DATABASE_URL`, OAuth-Secret) als `secrecy::SecretString` – maskiert in Debug/Logs.
- `ENCRYPTION_KEY`: AES-256-GCM (32 Bytes, Base64 in `.env`); verwendet für TOTP-Secrets und alle „Secrets at rest\" (z. B. future webhook tokens). Nonce random pro Verschlüsselung, im Ciphertext mitgeführt.
- API-Keys: nur SHA-256-Hash in DB (`api_key.key_hash`); Klartext wird exakt einmal bei Erzeugung angezeigt. Scopes granular, `expires_at`/`revoked_at` erzwungen.
- `.env`-Datei: Berechtigungen 0600, `.gitignore` forciert Ausschluss; Produktion: systemd `EnvironmentFile` mit gleichen Rechten.
- Keine Tokens/Secrets/private Message-Contente in Logs (Redaction im tracing-Layer; `ticket_message`-Inhalte nur in geschützten Ticket-Transkripten, Zugriff nur via RBAC).

## 5. Transport & Netzwerk

- Dashboard-LAN-only: Bind auf `DASHBOARD_BIND` (Default `0.0.0.0:8080`, empfohlen auf LAN-Interface einschränken); keine öffentliche Exposition, kein Reverse-Proxy nötig.
- Cookies: `Secure`-Flag (bei LAN ohne TLS optional konfigurierbar via `COOKIE_SECURE=false`), `HttpOnly`, `SameSite=Strict`.
- CSRF: SameSite=Strict + Double-Submit-Token für zustandsändernde REST-Aufrufe aus dem Browser.
- WebSocket: Auth über Session-Cookie beim Upgrade-Handshake; jede Guild-bezogene Subscription wird gegen RBAC geprüft; keine Cross-Guild-Streams.
- Externe API-Zugriffe (API-Keys) laufen über separaten Pfad mit eigenem Rate-Limit und Scope-Prüfung – unabhängig von Browser-Sessions (Spec §8).

## 6. Audit & Nachvollziehbarkeit

- `mod_log`, `security_event`, `backup`-Tabelle: jede sicherheitsrelevante Aktion persistent mit Actor, Zeitstempel, Kontext.
- Dashboard-Aktionen (Konfig-Änderungen, Nutzer-/Rollenverwaltung, Restore) werden als `audit_log`-Events erfasst (neue Tabelle, Migration in Phase 3; Design in `docs/database.md`).
- Fehler werden nie verschluckt: thiserror-Pfad bis zum Handler; WS-Stream + `notification`-Tabelle bei kritischen Fehlern (Spec §10/§12).

## 7. Systemhärtung

- systemd-Unit: `DynamicUser`-fähig, `ProtectSystem=strict`, `ReadWritePaths` nur für State-/Backup-Verzeichnisse, `NoNewPrivileges=true`.
- Backup-Dateien 0600, Restore nur mit Bestätigung + Dry-Run (Architektur-Doku §5, Spec §11).
- Wartungsmodus (`server.maintenance_mode`) sperrt schreibende Dashboard- und Bot-Aktionen sauber ab.
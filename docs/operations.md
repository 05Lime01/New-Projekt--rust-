# Betrieb: Backups, Wartung, Updates, Fehlerbehebung

## Backups & Wiederherstellung

### Automatik

- Der **Backup-Worker** prüft stündlich und sichert die Datenbank
  **wöchentlich** automatisch (Retention: 12 Backups, ADR 12)
- Erfolg/Fehlschlag landen als `system_event` im Dashboard-Protokoll
  (Fehler = kritisch)

### Manuell (Dashboard)

Tab **System** → „Jetzt sichern" → Backup erscheint in der Liste
(Datei, Größe, SHA-256, Typ).

### Wiederherstellung

⚠️ **Restore überschreibt die Live-Datenbank!** Der Dialog im Dashboard
fordert eine explizite Bestätigung ein. Der Ablauf (Spec §11):

1. **Integritätsprüfung**: SHA-256 des Backup-Files wird gegen den
   gespeicherten Checksummen-Wert verifiziert – Abweichung → Abbruch
2. **Sicherheitsbackup** des aktuellen Ist-Zustands (Typ `pre_update`)
3. Ersetzen der Live-DB + Hinweis auf sofortigen Dienst-Neustart
   (`sudo systemctl restart discord-bot`)

Dateinamen werden serverseitig gegen Pfad-Traversal validiert.

### Backup-Dateien

Liegen unter `backups/` (Produktion: `/opt/discord-bot/backups`).
Format: `backup-<JJJJMMDD>-<UHRZEIT>.db` – normale SQLite-Files, restore
auch manuell möglich: Service stoppen → File nach
`/var/lib/discord-bot/discord-bot.db` kopieren → Service starten.

## Wartungsmodus

Tab **Server** → Button „Wartungsmodus" (nur Bot-Besitzer):

- **Alle** Bot-Aktionen auf dem Server pausieren: Slash-Commands,
  Ticket-Aktionen, XP, Giveaways, Voice-Trigger, Security-Automation
- Nutzer erhalten in Discord eine klare Meldung
- Der Aktiv-Status (`enabled`) bleibt unverändert erhalten
- Jede Umschaltung wird im System-Protokoll erfasst

## Update-Prozess (manuell, Spec §15)

Updates werden **nicht** automatisch installiert. Empfehlung:

```bash
# 1. Backup erstellen (Dashboard: System → „Jetzt sichern")
# 2. Neue Version holen und bauen
git pull
sudo ./scripts/install.sh        # ist idempotent, baut + installiert neu
# 3. Dienst neu starten
sudo systemctl restart discord-bot
# 4. Prüfen
journalctl -u discord-bot -n 50 -f
curl -s http://localhost:8080/healthz
```

- Migrationen laufen beim Start automatisch aus; **Rückweg** ist der
  Restore des Sicherheits-Backups (siehe oben)
- Bei großen Changes: vorher zusätzlich `cp /var/lib/discord-bot/discord-bot.db` sichern
- Im Dashboard-System-Protokoll siehst du nach dem Start Fehler/Fortschritt

## Fehlerbehebung

| Symptom | Ursache/Lösung |
|---|---|
| Bot offline, `journalctl` zeigt Gateway-Fehler | `DISCORD_TOKEN` prüfen; Token ggf. im Developer Portal zurücksetzen |
| Dashboard zeigt „Verbindungsfehler" | Dienst läuft? `systemctl status discord-bot`; Port 8080 frei? |
| Login-Redirect schlägt fehl | Redirect-URI in der Discord-App muss **exakt** `http://<host>:8080/auth/callback` sein |
| „Server ist noch nicht aktiviert" | Server im Dashboard-Tab **Server** freischalten (Spec §3) |
| Slash-Commands tauchen nicht auf | Globale Commands brauchen bis ~1 h Propagation; Discord-App neu starten |
| Temp-Kanal wird nicht erstellt | Voice-Trigger-Kanal korrekt gesetzt? Server aktiv? Bot-Rechte `Connect/Speak/Move/Mute`? |
| „no rows returned" / DB-Fehler | `DATABASE_URL` prüfen, Datei-Berechtigung des `discordbot`-Benutzers |
| Backup schlägt fehl | `system_event` (Tab System) lesen; meist Pfad/Berechtigung unter `backups/` |
| Externe API liefert 403 | Schlüssel widerrufen/abgelaufen? Scope fehlt? Guild-Bindung? |
| Externe API liefert 429 | Rate-Limit: 120 Anfragen/Minute pro Schlüssel, `Retry-After` beachten |

### Logs

- **Produktion:** `journalctl -u discord-bot -f`
- **Entwicklung:** Umleitung in eine Datei, z. B. `./target/debug/discord-bot > bot.log 2>&1`
- Details zu Fehlern stehen mit Kontext (Guild-ID, Quelle) im
  Dashboard-System-Protokoll; Secrets werden **nie** geloggt

## Monitoring

Tab **System** (15-s-Polling): Bot-Verbindung, Datenbank, Uptime,
RAM, CPU-Last, Server-Anzahl, Fehler-Events (24 h).
Extern gleichwertig über `GET /api/v1/external/v1/system/status`
(Scope `stats:read`) oder WebSocket `/api/v1/external/v1/ws`.
# Master Development Specification (Referenzdokument)

> Quelle: Freitext-Abgabe des Projektgebers, 2026-12-22.
> Dieses Dokument ist die maßgebliche Anforderungsreferenz für alle Phasen.
> Abweichungen/Entscheidungen werden in `docs/architecture.md` (ADR) dokumentiert.

## 1. Projektziel

Entwickle einen professionellen, modularen und langfristig erweiterbaren Discord-Bot mit einem vollständigen Web-Dashboard.

Das System soll mehrere Discord-Server gleichzeitig verwalten können. Jeder Server erhält eigene Einstellungen, Module, Teams und Berechtigungen.

Der Bot soll auf einem eigenen Linux-System (Ubuntu Desktop) betrieben werden.

Das Projekt muss auf professionelle Wartbarkeit, Sicherheit, Stabilität und Erweiterbarkeit ausgelegt sein.

**Wichtigste Entwicklungsregel:**
Beginne nicht direkt mit der Programmierung. Analysiere zuerst die Anforderungen, erstelle einen vollständigen technischen Umsetzungsplan und warte auf meine Freigabe.

Entwickle anschliessend schrittweise. Jede Entwicklungsphase muss getestet, dokumentiert und von mir freigegeben werden, bevor die nächste Phase beginnt.

## 3. Multi-Guild-System

Der Bot muss mehrere Discord-Server gleichzeitig unterstützen.

Jeder Server benötigt:

- Eigene Modulkonfigurationen
- Eigene Moderationseinstellungen
- Eigene Ticketkategorien und Teams
- Eigene Rollen- und Berechtigungszuweisungen
- Eigene Auto-Moderation-Regeln
- Eigene XP-Einstellungen
- Eigene Spracheinstellungen
- Eigene Statistiken

Daten unterschiedlicher Server müssen konsequent voneinander getrennt sein.

Ein Serveradministrator darf niemals auf Daten oder Einstellungen anderer Server zugreifen können.

Neue Server werden nach der Bot-Einladung nicht automatisch aktiviert. Sie müssen zuerst vom Bot-Besitzer im Dashboard freigeschaltet werden.

## 4. Discord-Funktionen

Alle Bot-Befehle sollen ausschliesslich als Slash-Commands umgesetzt werden.

Interaktive Funktionen mit Buttons, Select-Menüs und Modals sind ausdrücklich erwünscht.

### Moderation

- Ban, Kick, Timeout, Warnsystem, Automatische Moderation, Mod-Logs, Anti-Spam, Anti-Raid, Erkennung verdächtiger Accounts, Erkennung von Bot-Accounts, Account-Alter-Prüfung, Join-Rate-Erkennung, Automatische Sicherheitsmassnahmen

### Sicherheitssystem

- Anti-Raid-Schutz, Anti-Spam-Schutz, Anti-Link- und Phishing-Schutz, Whitelist-System, Automatischer Lockdown, Erkennung ungewöhnlicher Beitrittsaktivität, Individuell konfigurierbare Sicherheitsregeln pro Server

### Community-System

- Automatische Rollenvergabe, Reaction Roles, XP- und Level-System, Ranglisten, Belohnungsrollen, Individuelle XP-Einstellungen, Umfragen und Abstimmungen, Giveaways, Server-Statistiken

### Temporäre Sprachkanäle

- Automatische Erstellung temporärer Sprachkanäle, Eigene Einstellungen, Benutzerlimits, Individuelle Kanalnamen, Verwaltung durch den jeweiligen Kanalbesitzer

## 5. Enterprise-Ticketsystem

Das Ticketsystem soll umfangreich und professionell umgesetzt werden.

Funktionen: Mehrere Ticketkategorien, Claim-System, Team-Zuweisung, Prioritäten, Ticket-Transkripte, Bewertungen, Ticket-Statistiken, Interne Team-Notizen, Automatisches Schliessen, Eskalationssystem, Verwaltung über das Dashboard.

Der Ticketzugriff wird über Teams organisiert. Teams müssen eigene Berechtigungen und Zuständigkeiten besitzen.

## 6. Web-Dashboard

Das Dashboard wird mit React und Vite entwickelt.

Designvorgaben: Modernes Admin-Dashboard, Dark Mode, Sidebar-Navigation, Übersichtliche Modulstruktur, Professionelle Benutzeroberfläche, Responsive Gestaltung, Klare Statusanzeigen, Live-Aktualisierungen.

Das Dashboard wird ausschliesslich im lokalen Heimnetzwerk erreichbar sein.

### Dashboard-Funktionen

- Serverübersicht, Modul-Konfiguration, Live-Logs, Ticket-Verwaltung, Moderationsübersicht, Statistiken und Diagramme, Benutzer- und Teamverwaltung, Bot-Systemstatus, Backup-Verwaltung, Wartungsmodus, Sicherheitsverwaltung

### Mehrsprachigkeit

- Unterstützt werden: Deutsch, Englisch. Die Sprache wird serverweit festgelegt.
## 7. Berechtigungs- und Rollensystem

Hybrides Berechtigungssystem, kombiniert aus:

1. Discord-Rollen und Discord-Berechtigungen
2. Eigene Dashboard-Rollen und Berechtigungen

Das Dashboard benötigt ein eigenes RBAC-System (Role-Based Access Control). Berechtigungen müssen granular vergeben werden können.

Der Bot-Besitzer besitzt uneingeschränkten globalen Zugriff auf sämtliche Server, Module und Systeme. Globale Besitzerrechte müssen strikt von normalen Serveradministratorrechten getrennt sein.

## 8. Authentifizierung und Sicherheit

Die Dashboard-Anmeldung erfolgt über Discord OAuth2. Eine zusätzliche Zwei-Faktor-Authentifizierung soll optional verfügbar sein.

Sicherheitsanforderungen: Sichere Session-Verwaltung, CSRF-Schutz, Schutz vor XSS und SQL-Injection, Rate Limiting, Sichere Passwort- und Tokenverarbeitung, Verschlüsselte Speicherung sensibler Zugangsdaten, Sichere API-Key-Verwaltung, Granulare API-Berechtigungen, Ablauf und Widerruf von API-Keys, Validierung sämtlicher Eingaben, Strikte Prüfung von Benutzerberechtigungen, Sichere WebSocket-Verbindungen.

Externe API-Zugriffe müssen unabhängig vom lokal erreichbaren Dashboard abgesichert sein.

## 9. Datenbank

Verwende PostgreSQL mit Prisma ORM.

Die Datenbank muss sauber strukturiert und relational aufgebaut sein.

Erforderliche Bereiche: Server, Benutzer, Rollen und Berechtigungen, Moderation, Warnungen, Tickets, Ticket-Teams, Ticket-Notizen, XP und Level, Giveaways, Umfragen, Konfigurationen, Logs, Backups, API-Keys, Systeminformationen.

Nutze sinnvolle Beziehungen, Fremdschlüssel, Indizes und Datenbankconstraints. Daten müssen serverbezogen eindeutig zugeordnet werden. Daten werden grundsätzlich unbegrenzt gespeichert, bis sie manuell gelöscht werden. Datenbankmigrationen müssen nachvollziehbar und sicher durchgeführt werden.

## 10. Logging und Monitoring

Zu überwachen: CPU-Auslastung, RAM-Auslastung, Datenbankstatus, Bot-Latenz, Fehler, Bot-Verfügbarkeit.

Logging-Anforderungen: Bot-Fehler, Systemereignisse, Zeitstempel, Fehlerursachen, Kontextinformationen, Übersichtliche Darstellung im Dashboard.

Fehler dürfen nicht stillschweigend verschluckt werden. Keine sensiblen Tokens, Zugangsdaten oder privaten Inhalte in Logs speichern.
## 11. Backup-System

- Automatische Backups einmal pro Woche, Manuelle Backups, Backup-Verwaltung im Dashboard, Wiederherstellung des Gesamtsystems, Wiederherstellung einzelner Server, Wiederherstellung einzelner Module, Integritätsprüfung der Backups, Fehlerbenachrichtigungen, Erfolgsbenachrichtigungen
- Backups müssen vor kritischen Änderungen möglich sein. Eine Wiederherstellung darf bestehende Daten nicht unkontrolliert überschreiben.

## 12. Benachrichtigungen

- Discord-Nachrichten, Dashboard-Benachrichtigungen, Kritische Systemwarnungen
- Insbesondere kritische Fehler, Sicherheitsereignisse und Backup-Probleme müssen zuverlässig gemeldet werden.

## 13. API und Echtzeitkommunikation

- REST API, WebSocket für Live-Daten, API-Keys für externe Integrationen
- Die API muss versioniert und dokumentiert sein. Externe Integrationen dürfen nur auf ausdrücklich freigegebene Funktionen und Daten zugreifen. Alle API-Zugriffe müssen validiert und autorisiert werden.

## 14. Systembetrieb

Der Bot läuft auf Ubuntu Desktop. Die Ausführung erfolgt über systemd.

- Automatischer Start beim Systemstart, Automatischer Neustart bei Fehlern, Zuverlässige Prozessüberwachung, Sauberes Herunterfahren, Wartungsmodus über das Dashboard, Geordnete Fehlerbehandlung, Kontrollierte Datenbankverbindungen

Redis darf bei Bedarf ergänzt werden.

## 15. Updates und Installation

Automatisches Installationsskript: Systemvoraussetzungen prüfen, Abhängigkeiten installieren, Node.js und benötigte Pakete prüfen, PostgreSQL vorbereiten, Datenbankverbindungen konfigurieren, Prisma-Migrationen ausführen, Verzeichnisstruktur einrichten, Berechtigungen setzen, systemd-Dienst einrichten, Konfiguration vorbereiten.

Updates werden im Dashboard beziehungsweise über Systemmeldungen angezeigt. Die Installation von Updates erfolgt manuell. Vor kritischen Updates muss ein Backup erstellt werden.

## 16. Qualitätssicherung und Tests

Verpflichtend: Unit-Tests, Integrationstests, End-to-End-Tests. Jedes Modul muss separat testbar sein.
## 17. Dokumentation

Vollständige technische Dokumentation: Projektübersicht, Architektur, Verzeichnisstruktur, Installation, Konfiguration, Datenbankstruktur, Datenbankmigrationen, API-Dokumentation, WebSocket-Dokumentation, Berechtigungssystem, Modulübersicht, Backup und Wiederherstellung, Wartung, Fehlerbehebung, Update-Prozess.

## 18. Entwicklungsphasen und Freigabeprozess

- Phase 1: Analyse und Architektur (kein produktiver Funktionscode)
- Phase 2: Grundsystem (Projektstruktur, Konfiguration, Datenbank, Prisma, Express, Discord-Bot-Verbindung, systemd)
- Phase 3: Authentifizierung und Dashboard (Discord OAuth2, RBAC, React-Dashboard, Serververwaltung, Grundeinstellungen)
- Phase 4: Moderation und Sicherheit (Moderationssystem, Warnsystem, Auto-Moderation, Anti-Raid, Anti-Spam)
- Phase 5: Ticketsystem (Ticketverwaltung, Teams, Claim, Prioritäten, Transkripte, Eskalationen)
- Phase 6: Community-Funktionen (XP-System, Rollenvergabe, Giveaways, Umfragen, temporäre Sprachkanäle)
- Phase 7: Monitoring und Systemverwaltung (Logs, Monitoring, Backups, Wiederherstellung, Wartungsmodus, Benachrichtigungen)
- Phase 8: API und externe Integrationen (REST API, API-Keys, WebSocket, Zugriffskontrolle)
- Phase 9: Qualitätssicherung (vollständige Tests, Sicherheitsprüfung, Performanceprüfung, Fehlerbehebung)
- Phase 10: Abschluss (Installationsskript, vollständige Dokumentation, Produktionsvorbereitung, Abnahme)

Nach jeder Phase: 1. Ergebnisse präsentieren. 2. Änderungen dokumentieren. 3. Tests durchführen. 4. Bekannte Fehler und offene Punkte auflisten. 5. Freigabe abwarten. Ohne ausdrückliche Freigabe darf keine nächste Phase begonnen werden.

## 19. Allgemeine Entwicklungsregeln

Keine unnötig komplizierte Architektur, keine riesigen Dateien mit unübersichtlichem Code, klare Trennung der Module, wiederverwendbare Funktionen, einheitliche Namenskonventionen, saubere Fehlerbehandlung, keine fest eingebauten Zugangsdaten, keine ungesicherten administrativen Funktionen, keine doppelten Implementierungen, keine ungetesteten kritischen Änderungen, bestehende Funktionen dürfen nicht ohne Grund beschädigt werden, technische Entscheidungen müssen nachvollziehbar dokumentiert werden.

Der Code soll professionell, sauber, modular und langfristig wartbar sein.

## 20. Zusatzanweisungen des Projektgebers (2026-12-22)

- „füge das alles hinzu" – die Master-Spezifikation gilt als maßgebliche Referenz für alle Phasen (dieses Dokument).
- „arbeite so viel du kannst in Rust" – Backend, Bot, API, Worker, Datenbankzugriff: Rust.
- „für webseite lass ich dir freienlauf" – freie Technology-Wahl für das Frontend; die Vorgabe „React + Vite" aus §6 bleibt bestehen, da sie mit „Freienlauf" nicht kollidiert.

Zusätzlich getestet werden müssen: Berechtigungen, Multi-Guild-Datentrennung, API-Sicherheit, Datenbankoperationen, Ticketzugriffe, Moderationsfunktionen, Backup und Wiederherstellung, Fehlerbehandlung, Neustartverhalten.

Keine Phase gilt als abgeschlossen, solange kritische Tests fehlschlagen.
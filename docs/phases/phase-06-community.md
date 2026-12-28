# Phase 6: Community-Funktionen (+ Dashboard-Nachtrag)

Status: ✅ abgeschlossen

## Discord-Funktionen (ursprünglich, Phase 6)

- XP- & Level-System (`/rank`, `/leaderboard`), Belohnungsrollen
- Giveaways (`/giveaway start|end`, Teilnehmer-Buttons)
- Umfragen (`/poll`, `poll_end`, Voting-Buttons)
- Reaction Roles & Auto-Roles
- Temporäre Sprachkanäle (Join-to-Create, Control-Panel, Presets) –
  Details siehe TempVoice-Doku und `docs/phases/` (Phase-6-Erweiterung)

## Dashboard-Nachtrag (2026-12-28): Community-Tab

Der Sidebar-Eintrag „Community" war previously ein Platzhalter. Jetzt live:

- **API:** `GET /api/v1/servers/{guild_id}/community` (RBAC via
  `ensure_access`, strikte Guild-Isolation) liefert in einem Roundtrip:
  - XP-Konfiguration + Top-10-Rangliste + Mitgliederzahl
  - Giveaways (neueste 10) mit Teilnehmerzahlen
  - Umfragen (neueste 10) mit Stimmenzahlen
  - Belohnungsrollen, Reaction-Roles, Auto-Rolle
- **DB-Fehler werden nicht verschluckt** (500 + Log, Spec §10)
- **Frontend:** `CommunityView.tsx` – Serverauswahl, 4 Kacheln,
  Ranglisten-/Giveaway-/Umfragen-Tabellen, Rollen-Liste
- **Tests:** 3 neue (Daten-Anzeige, Cross-Guild-Verweigerung, Login-Pflicht)

Verifikation: 101/101 Tests, clippy/fmt sauber, tsc + Build ok,
`/api/v1/servers/{id}/community` ohne Login = 401, Bundle enthält die Ansicht.
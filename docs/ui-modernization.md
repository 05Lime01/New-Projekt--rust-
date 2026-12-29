# UI-Modernisierung – Änderungsbericht

**Datum:** 2026-12-29 · **Umfang:** vollständige visuelle & technische Überarbeitung des Dashboards

## 1. Designkonzept

**„Dark Glass SaaS“** – dunkle Basis mit radialen Farbakzenten, Glassmorphism
(`backdrop-filter: blur + saturate`), weiche Schatten, dezente Animationen.

Zentrale Design-Tokens in `:root` (dashboard/src/styles.css):
- Flächen: `--bg`, `--surface` (halbtransparent), `--surface-hover`, `--border`
- Text: `--text`, `--text-secondary`, `--muted`, `--subtle`
- Akzent/Status: `--accent` (#5865f2), `--ok`, `--warn`, `--danger` inkl. `-bg`-Varianten
- Effekte: `--shadow-sm/md/lg`, `--glass`, Radien `--r-sm/md/lg`

## 2. Umgesetzte Änderungen

### CSS (`src/styles.css`, komplett neu: ~1080 Zeilen, 150 Regeln)
- **Einheitliches Buttons-System**: `button`, `.button`, `.primary`, `.secondary`,
  `.danger`, `.small` – vorher drei sich überlagernde Definitionen (inkl. doppelter
  `button.secondary`-Regeln), jetzt eine kanonische Hierarchie + `:focus-visible`-Ringe
- **Glassmorphism** für Sidebar, Karten und Kacheln; Sidebar mit aktivem
  Akzentbalken, Hover-Verschiebung, Gradient-Brand-Titel
- **Hintergrund**: fixe radiale Gradient-Akzente statt flachem Dark
- **Tabellen**: eine kanonische Definition (vorher `.table` UND `table.table` doppelt
  mit/conflicting Werten), uppercase-Header, Hover-/Selected-Zustände
- **Formulare**: einheitliche Inputs/Selects mit Fokus-Ring, `accent-color` für
  Checkboxen, native Dropdown-Options dunkel gefärbt
- **Badges/Chips**: abgestufte Statusfarben mit halbtransparenten Hintergründen
- **Responsive**: Breakpoints 1100px (Split→1 Spalte), 860px (Sidebar→Top-Leiste),
  520px (Mobile-Feinschliff, Toolbar gestapelt)
- **Motion**: `fade-up` für Main-Inhalt, Hover-Lift auf Kacheln,
  `prefers-reduced-motion`-Abschaltung (Barrierefreiheit)
- **Scrollbars** & `::selection` im Design

### Komponenten
- `ServersView.tsx`: Inline-Styles (`style={{marginLeft}}`) entfernt →
  `.badge-gap` bzw. Nachbar-Selektoren (kein CSS-Hack mehr)
- Alle 8 Views (Übersicht, Server, Sicherheit, Tickets, TempVoice, System,
  API-Keys, Community) nutzen automatisch das neue System – keine Funktions-
  änderungen an Datenflüssen/RBAC

## 3. Behobene Darstellungsprobleme

| Problem | Lösung |
|---|---|
| Doppelte/widersprüchliche `button.secondary`-Regeln (transparent vs. gefüllt) | Eine Definition |
| Doppelte Tabellen-Definitionen (`.table` + `table.table`) mit/conflicting Borders | Kanonische `.table`-Regeln |
| Buttons in Tabellenzellen ohne Abstand (Inline-Style-Flickwerk) | `.badge-gap` + Nachbar-Selektoren |
| Karten ohne glassartiger Tiefe, harte Kanten | Surface+Blur+Shadow+Radius-System |
| Tabellenscroll auf Mobile brach Layout | `.table-card { overflow-x: auto }` + `-webkit-overflow-scrolling` |
| Sidebar auf Mobile unbrauchbar | Horizontal-Topnavigation < 860px |
| Kein sichtbarer Fokuszustand (Tastatur) | `:focus-visible`-Ringe |
| Animationen für motion-empfindliche Nutzer | `prefers-reduced-motion` |

## 4. Verifikation

- `npx tsc --noEmit`: 0 Fehler
- `npm run build`: ✓ (CSS 14,4 kB / gzip 3,8 kB; JS 191,8 kB / gzip 56,6 kB)
- CSS-Klammern-Balance: 150/150 ✓
- Alle in TSX verwendeten Klassen im CSS abgedeckt (automatisierter Abgleich)
- Bot serviert das neue Bundle (`index-DMw7dSdb.css`) auf Port 8080 ✓
- Keine neuen Abhängigkeiten (reines CSS, kein Framework)

## 5. Bekannte/restierende Punkte

- Browser-Konsole wurde nicht live geprüft (kein Headless-Browser in der
  Umgebung) – TypeScript-Build und Klassenabgleich ersetzen statischen Check;
  visuellFinalprüfung empfohlen (Strg+Shift+R für Cache)
- `window.confirm()`-Dialoge (Backup löschen/wiederherstellen) sind nativ –
  ein eigener Modal-Dialog wäre der nächste Schritt, ändert aber Logik

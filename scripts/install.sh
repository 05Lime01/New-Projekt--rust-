#!/usr/bin/env bash
# =============================================================================
# Installationsskript – Multi-Guild Discord Bot mit Admin-Dashboard
# (Spezifikation §15)
#
# Prüft Voraussetzungen, baut das Projekt (Release), richtet Verzeichnisse,
# Konfiguration und systemd-Dienst ein. Idempotent: erneut ausführen zum
# Update (siehe docs/operations.md#update-prozess).
#
# Verwendung (als root oder mit sudo):
#   sudo ./scripts/install.sh
#
# Hinweis: Das Projekt nutzt bewusst SQLite statt PostgreSQL/Prisma
# (dokumentierter ADR in docs/architecture.md) – das Skript richtet
# entsprechend ein.
# =============================================================================
set -euo pipefail

APP_NAME="discord-bot"
INSTALL_DIR="/opt/${APP_NAME}"
CONFIG_DIR="/etc/${APP_NAME}"
DATA_DIR="/var/lib/${APP_NAME}"
BACKUP_DIR="${INSTALL_DIR}/backups"
SERVICE_USER="discordbot"
REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

log()  { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
fail() { printf '\033[1;31mFEHLER:\033[0m %s\n' "$*" >&2; exit 1; }

# ---------------------------------------------------------------------------
# 1. Voraussetzungen prüfen
# ---------------------------------------------------------------------------
log "Prüfe Systemvoraussetzungen …"
[[ $EUID -eq 0 ]] || fail "Bitte mit sudo ausführen (benötigt root für systemd)."
command -v cargo >/dev/null 2>&1 || fail "Rust/Cargo fehlt. Installation: https://rustup.rs"
command -v node  >/dev/null 2>&1 || fail "Node.js fehlt (>= 18). Installation: https://nodejs.org"
command -v npm   >/dev/null 2>&1 || fail "npm fehlt."
command -v systemctl >/dev/null 2>&1 || fail "systemd nicht verfügbar."

CARGO_VERSION="$(cargo --version | awk '{print $2}')"
NODE_VERSION="$(node --version)"
log "Cargo ${CARGO_VERSION} · Node ${NODE_VERSION} · OK"

# ---------------------------------------------------------------------------
# 2. Dashboard-Frontend bauen (React + Vite)
# ---------------------------------------------------------------------------
log "Baue Dashboard-Frontend …"
cd "${REPO_DIR}/dashboard"
[[ -d node_modules ]] || npm ci --no-audit --no-fund
npm run build
[[ -f dist/index.html ]] || fail "Dashboard-Build fehlgeschlagen (dist/index.html fehlt)."

# ---------------------------------------------------------------------------
# 3. Rust-Binary bauen (Release)
# ---------------------------------------------------------------------------
log "Baue ${APP_NAME} (Release) – das kann einige Minuten dauern …"
cd "${REPO_DIR}"
cargo build --release
BIN="target/release/${APP_NAME}"
[[ -f "${BIN}" ]] || fail "Release-Build fehlgeschlagen."

# ---------------------------------------------------------------------------
# 4. Dienstbenutzer + Verzeichnisse
# ---------------------------------------------------------------------------
log "Richte Benutzer und Verzeichnisse ein …"
if ! id "${SERVICE_USER}" >/dev/null 2>&1; then
    useradd --system --home-dir "${DATA_DIR}" --shell /usr/sbin/nologin "${SERVICE_USER}"
fi
mkdir -p "${INSTALL_DIR}/bin" "${BACKUP_DIR}" "${DATA_DIR}"
install -m 0755 "${BIN}" "${INSTALL_DIR}/bin/${APP_NAME}"
chown -R "${SERVICE_USER}:${SERVICE_USER}" "${DATA_DIR}" "${BACKUP_DIR}"

# ---------------------------------------------------------------------------
# 5. Konfiguration
# ---------------------------------------------------------------------------
if [[ ! -f "${CONFIG_DIR}/config.env" ]]; then
    log "Lege Konfiguration an: ${CONFIG_DIR}/config.env"
    mkdir -p "${CONFIG_DIR}"
    cat > "${CONFIG_DIR}/config.env" <<'ENVEOF'
# Pflicht – siehe .env.example für alle Optionen
DATABASE_URL=sqlite:///var/lib/discord-bot/discord-bot.db
DISCORD_TOKEN=BITTE-AUSFUELLEN
DASHBOARD_BIND=0.0.0.0:8080
OAUTH2_CLIENT_ID=BITTE-AUSFUELLEN
OAUTH2_CLIENT_SECRET=BITTE-AUSFUELLEN
BOT_OWNER_IDS=DEINE-DISCORD-ID
COOKIE_SECURE=false
LOG_LEVEL=info
ENVEOF
    chmod 600 "${CONFIG_DIR}/config.env"
    chown -R "${SERVICE_USER}:${SERVICE_USER}" "${CONFIG_DIR}"
    log ">>> WICHTIG: ${CONFIG_DIR}/config.env jetzt mit echten Werten füllen!"
else
    log "Konfiguration vorhanden – unverändert gelassen."
fi

# ---------------------------------------------------------------------------
# 6. systemd-Dienst
# ---------------------------------------------------------------------------
log "Richte systemd-Dienst ein …"
install -m 0644 "${REPO_DIR}/deploy/bot.service" /etc/systemd/system/${APP_NAME}.service
systemctl daemon-reload
systemctl enable ${APP_NAME}.service

log "Fertig!"
echo
echo "Nächste Schritte:"
echo "  1. sudo nano ${CONFIG_DIR}/config.env      # Token, Owner-IDs, OAuth2"
echo "  2. sudo systemctl start ${APP_NAME}"
echo "  3. Journal prüfen:  journalctl -u ${APP_NAME} -f"
echo "  4. Dashboard:       http://<host>:8080/"
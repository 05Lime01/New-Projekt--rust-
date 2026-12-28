import { useEffect, useState } from 'react';
import {
  getSystemStatus,
  getSystemEvents,
  getBackups,
  createBackup,
  deleteBackup,
  restoreBackup,
} from './api';
import type { SystemStatus, SystemEvent, BackupInfo } from './api';

function fmtUptime(seconds: number): string {
  const d = Math.floor(seconds / 86400);
  const h = Math.floor((seconds % 86400) / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m`;
}

function fmtBytes(bytes: number): string {
  if (bytes <= 0) return '–';
  const mb = bytes / (1024 * 1024);
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${mb.toFixed(0)} MB`;
}

const LEVEL_COLORS: Record<string, string> = {
  info: 'ok',
  warn: 'warn',
  error: 'warn',
  critical: 'warn',
};

/**
 * System monitoring & backups (Phase 7).
 *
 * Live status tiles (uptime, bot, database, memory), the structured system
 * event log and backup management (manual backup, list, delete, restore).
 * Mutations are bot-owner-only and enforced server-side.
 */
export default function SystemView() {
  const [status, setStatus] = useState<SystemStatus | null>(null);
  const [events, setEvents] = useState<SystemEvent[] | null>(null);
  const [backups, setBackups] = useState<BackupInfo[] | null>(null);
  const [levelFilter, setLevelFilter] = useState<string>('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  // Poll status + backups every 15 s; events on demand.
  useEffect(() => {
    let cancelled = false;
    async function load() {
      try {
        const [st, bk] = await Promise.all([getSystemStatus(), getBackups()]);
        if (cancelled) return;
        setStatus(st);
        setBackups(bk.backups);
        setError(null);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    }
    void load();
    const timer = setInterval(() => void load(), 15000);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const data = await getSystemEvents(levelFilter || undefined);
        if (!cancelled) setEvents(data.events);
      } catch (e) {
        if (!cancelled) setEvents(null);
        if (!cancelled && e instanceof Error) setError(e.message);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [levelFilter]);

  async function onCreateBackup() {
    setBusy(true);
    setError(null);
    try {
      await createBackup();
      const data = await getBackups();
      setBackups(data.backups);
      setNotice('Backup erstellt ✓');
      setTimeout(() => setNotice(null), 3000);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onDeleteBackup(id: number) {
    if (!window.confirm('Backup wirklich löschen?')) return;
    setBusy(true);
    setError(null);
    try {
      await deleteBackup(id);
      const data = await getBackups();
      setBackups(data.backups);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onRestoreBackup(id: number, filename: string) {
    if (
      !window.confirm(
        `Backup ${filename} wiederherstellen?\n\n` +
          'Die aktuelle Datenbank wird vorher gesichert. Danach ist ein Neustart nötig.',
      )
    )
      return;
    setBusy(true);
    setError(null);
    try {
      const warning = await restoreBackup(id);
      setNotice(warning || 'Wiederherstellung abgeschlossen ✓');
      setTimeout(() => setNotice(null), 8000);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div>
      {error && <div className="card error">{error}</div>}
      {notice && <div className="card ok">{notice}</div>}

      <div className="card">
        <h2>Systemstatus</h2>
        {!status && <p className="muted">Lade Status…</p>}
        {status && (
          <div className="grid">
            <div className="tile">
              <h3>Bot</h3>
              <p className={status.bot_connected ? 'ok' : 'warn'}>
                {status.bot_connected ? 'verbunden' : 'getrennt'}
              </p>
            </div>
            <div className="tile">
              <h3>Datenbank</h3>
              <p className={status.database === 'ok' ? 'ok' : 'warn'}>
                {status.database}
              </p>
            </div>
            <div className="tile">
              <h3>Uptime</h3>
              <p>{fmtUptime(status.uptime_s)}</p>
            </div>
            <div className="tile">
              <h3>RAM</h3>
              <p>
                {fmtBytes(status.mem_total_bytes - status.mem_available_bytes)} /{' '}
                {fmtBytes(status.mem_total_bytes)}
              </p>
            </div>
            <div className="tile">
              <h3>CPU-Last (1m)</h3>
              <p>{status.cpu_load_1m?.toFixed(2) ?? '–'}</p>
            </div>
            <div className="tile">
              <h3>Server</h3>
              <p>{status.server_count}</p>
            </div>
            <div className="tile">
              <h3>Fehler (24h)</h3>
              <p className={status.error_events_24h > 0 ? 'warn' : 'ok'}>
                {status.error_events_24h}
              </p>
            </div>
            <div className="tile">
              <h3>Version</h3>
              <p>{status.version}</p>
            </div>
          </div>
        )}
      </div>

      <div className="card">
        <h2>System-Protokoll</h2>
        <label>
          Filter:{' '}
          <select
            value={levelFilter}
            onChange={(e) => setLevelFilter(e.target.value)}
            className="select short"
          >
            <option value="">Alle</option>
            <option value="info">Info</option>
            <option value="warn">Warn</option>
            <option value="error">Fehler</option>
            <option value="critical">Kritisch</option>
          </select>
        </label>
        {!events && <p className="muted">Lade Protokoll…</p>}
        {events && events.length === 0 && (
          <p className="muted">Keine Einträge.</p>
        )}
        {events && events.length > 0 && (
          <table className="table">
            <thead>
              <tr>
                <th>Zeit</th>
                <th>Stufe</th>
                <th>Quelle</th>
                <th>Meldung</th>
              </tr>
            </thead>
            <tbody>
              {events.map((ev) => (
                <tr key={ev.id}>
                  <td className="small">
                    {ev.created_at.replace('T', ' ').slice(0, 19)}
                  </td>
                  <td>
                    <span className={LEVEL_COLORS[ev.level] ?? ''}>
                      {ev.level}
                    </span>
                  </td>
                  <td>{ev.source}</td>
                  <td>{ev.message}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      <div className="card">
        <h2>
          Backups{' '}
          <button
            className="button primary small"
            onClick={() => void onCreateBackup()}
            disabled={busy}
          >
            Jetzt sichern
          </button>
        </h2>
        <p className="muted small">
          Automatische Backups wöchentlich (Retention: 12). Wiederherstellung
          sichert den aktuellen Stand zuerst und verlangt einen Neustart.
        </p>
        {!backups && <p className="muted">Lade Backups…</p>}
        {backups && backups.length === 0 && (
          <p className="muted">Noch keine Backups.</p>
        )}
        {backups && backups.length > 0 && (
          <table className="table">
            <thead>
              <tr>
                <th>Zeit</th>
                <th>Datei</th>
                <th>Größe</th>
                <th>Typ</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              {backups.map((b) => (
                <tr key={b.id}>
                  <td className="small">
                    {b.filename.replace('backup-', '').replace('.db', '').replace('-', ' ')}
                  </td>
                  <td className="mono small">{b.filename}</td>
                  <td>{fmtBytes(b.size_bytes)}</td>
                  <td>
                    <span className="badge">
                      {b.kind === 'auto' ? 'Automatisch' : 'Manuell'}
                    </span>
                  </td>
                  <td>
                    <button
                      className="button small"
                      onClick={() => void onRestoreBackup(b.id, b.filename)}
                      disabled={busy}
                    >
                      Wiederherstellen
                    </button>{' '}
                    <button
                      className="button small danger"
                      onClick={() => void onDeleteBackup(b.id)}
                      disabled={busy}
                    >
                      Löschen
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}

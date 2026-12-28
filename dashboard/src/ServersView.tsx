import { useEffect, useState } from 'react';
import { getServers, setServerEnabled, setServerMaintenance } from './api';
import type { ServerInfo } from './api';

/**
 * Server overview (Phase 3).
 *
 * The backend applies strict multi-guild isolation: owners see every
 * registered guild, everyone else only enabled guilds they hold a
 * dashboard role in. Enable/disable controls are owner-only.
 */
export default function ServersView() {
  const [servers, setServers] = useState<ServerInfo[] | null>(null);
  const [isOwner, setIsOwner] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const data = await getServers();
        if (cancelled) return;
        setServers(data.servers);
        setIsOwner(data.is_owner);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  async function toggle(server: ServerInfo) {
    setBusyId(server.guild_id);
    setError(null);
    try {
      await setServerEnabled(server.guild_id, !server.enabled);
      setServers((prev) =>
        prev?.map((s) =>
          s.guild_id === server.guild_id ? { ...s, enabled: !s.enabled } : s,
        ) ?? null,
      );
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  }

  async function toggleMaintenance(server: ServerInfo) {
    setBusyId(server.guild_id);
    setError(null);
    try {
      await setServerMaintenance(server.guild_id, !server.maintenance_mode);
      setServers((prev) =>
        prev?.map((s) =>
          s.guild_id === server.guild_id
            ? { ...s, maintenance_mode: !s.maintenance_mode }
            : s,
        ) ?? null,
      );
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  }

  if (error) {
    return <div className="card error"><h2>Fehler</h2><p>{error}</p></div>;
  }
  if (!servers) {
    return <div className="card">Lade Server…</div>;
  }
  if (servers.length === 0) {
    return (
      <div className="card">
        <h2>Keine Server</h2>
        <p>
          {isOwner
            ? 'Sobald der Bot einem Server beitritt, erscheint er hier (inaktiv) und kann freigeschaltet werden.'
            : 'Du hast aktuell keinen Zugriff auf einen aktiven Server.'}
        </p>
      </div>
    );
  }

  return (
    <div className="card">
      <h2>Serverübersicht</h2>
      <table className="table">
        <thead>
          <tr>
            <th>Server</th>
            <th>Status</th>
            <th>Sprache</th>
            <th>Freigeschaltet seit</th>
            {isOwner && <th>Aktion</th>}
          </tr>
        </thead>
        <tbody>
          {servers.map((s) => (
            <tr key={s.guild_id}>
              <td>
                <strong>{s.name ?? `Server ${s.guild_id}`}</strong>
                <div className="muted small">{s.guild_id}</div>
              </td>
              <td>
                <span className={s.enabled ? 'badge ok' : 'badge warn'}>
                  {s.enabled ? 'Aktiv' : 'Inaktiv'}
                </span>
                {s.maintenance_mode && (
                  <span className="badge danger" style={{ marginLeft: 6 }}>
                    Wartung
                  </span>
                )}
              </td>
              <td>{s.language.toUpperCase()}</td>
              <td>{s.enabled_at ?? '—'}</td>
              {isOwner && (
                <td>
                  <button
                    className={s.enabled ? 'secondary' : 'primary'}
                    disabled={busyId === s.guild_id}
                    onClick={() => toggle(s)}
                  >
                    {s.enabled ? 'Deaktivieren' : 'Freischalten'}
                  </button>
                  <button
                    className={s.maintenance_mode ? 'primary' : 'secondary'}
                    style={{ marginLeft: 6 }}
                    disabled={busyId === s.guild_id}
                    onClick={() => toggleMaintenance(s)}
                  >
                    {s.maintenance_mode ? 'Wartung beenden' : 'Wartungsmodus'}
                  </button>
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
      {error && <p className="error">{error}</p>}
    </div>
  );
}
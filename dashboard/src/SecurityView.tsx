import { useEffect, useState } from 'react';
import {
  getServers,
  getSecurity,
  saveSecurity,
  getSecurityEvents,
  getModCases,
} from './api';
import type {
  ServerInfo,
  SecuritySettings,
  SecurityEvent,
  ModCase,
} from './api';

const AUTO_ACTIONS = ['warn', 'timeout', 'kick', 'ban', 'none'] as const;

type LogTab = 'events' | 'cases';

/**
 * Security & moderation overview (Phase 4).
 *
 * Lets the user pick a server they have access to, edit its anti-spam /
 * anti-raid / whitelist settings and review the security event log and
 * moderation case log. All access is enforced server-side (RBAC).
 */
export default function SecurityView() {
  const [servers, setServers] = useState<ServerInfo[] | null>(null);
  const [guildId, setGuildId] = useState<string>('');
  const [settings, setSettings] = useState<SecuritySettings | null>(null);
  const [whitelistInput, setWhitelistInput] = useState('');
  const [events, setEvents] = useState<SecurityEvent[] | null>(null);
  const [cases, setCases] = useState<ModCase[] | null>(null);
  const [logTab, setLogTab] = useState<LogTab>('events');
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);

  // Load the accessible server list once.
  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const data = await getServers();
        if (cancelled) return;
        const accessible = data.servers.filter((s) => s.enabled || data.is_owner);
        setServers(accessible);
        if (accessible.length > 0) setGuildId(accessible[0].guild_id);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  // Load config + logs whenever the selected server changes.
  useEffect(() => {
    if (!guildId) return;
    let cancelled = false;
    setSettings(null);
    setEvents(null);
    setCases(null);
    setError(null);
    void (async () => {
      try {
        const [sec, ev, cs] = await Promise.all([
          getSecurity(guildId),
          getSecurityEvents(guildId),
          getModCases(guildId),
        ]);
        if (cancelled) return;
        setSettings(sec.settings);
        setEvents(ev);
        setCases(cs);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [guildId]);

  function patch(partial: Partial<SecuritySettings>) {
    setSettings((prev) => (prev ? { ...prev, ...partial } : prev));
  }

  async function onSave() {
    if (!settings) return;
    setSaving(true);
    setError(null);
    setSaved(false);
    try {
      await saveSecurity(guildId, settings);
      setSaved(true);
      setTimeout(() => setSaved(false), 3000);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  function addWhitelistDomain() {
    const domain = whitelistInput.trim().toLowerCase();
    if (!domain || !settings || settings.link_whitelist.includes(domain)) {
      setWhitelistInput('');
      return;
    }
    patch({ link_whitelist: [...settings.link_whitelist, domain] });
    setWhitelistInput('');
  }

  if (error && !servers) {
    return (
      <div className="card error">
        <h2>Fehler</h2>
        <p>{error}</p>
      </div>
    );
  }
  if (!servers) {
    return <div className="card">Lade Server…</div>;
  }
  if (servers.length === 0) {
    return (
      <div className="card">
        <h2>Kein Zugriff</h2>
        <p>
          Du hast aktuell keinen Zugriff auf einen Server. Der Bot-Besitzer muss
          dir eine Dashboard-Rolle zuweisen.
        </p>
      </div>
    );
  }

  const selected = servers.find((s) => s.guild_id === guildId);

  return (
    <div>
      <div className="card">
        <h2>Server</h2>
        <select
          value={guildId}
          onChange={(e) => setGuildId(e.target.value)}
          className="select"
        >
          {servers.map((s) => (
            <option key={s.guild_id} value={s.guild_id}>
              {s.name ?? `Server ${s.guild_id}`}
            </option>
          ))}
        </select>
        {selected && !selected.enabled && (
          <p className="muted small">
            Hinweis: Dieser Server ist derzeit nicht freigeschaltet.
          </p>
        )}
      </div>

      {settings && (
        <div className="card">
          <h2>Sicherheitseinstellungen</h2>
          <div className="form-grid">
            <label>
              <input
                type="checkbox"
                checked={settings.antispam_enabled}
                onChange={(e) => patch({ antispam_enabled: e.target.checked })}
              />{' '}
              Anti-Spam aktiv
            </label>
            <label>
              Max. Nachrichten:
              <input
                type="number"
                min={1}
                value={settings.antispam_max_msgs}
                onChange={(e) =>
                  patch({ antispam_max_msgs: Number(e.target.value) })
                }
                className="input short"
              />
            </label>
            <label>
              Intervall (Sek.):
              <input
                type="number"
                min={1}
                value={settings.antispam_interval_s}
                onChange={(e) =>
                  patch({ antispam_interval_s: Number(e.target.value) })
                }
                className="input short"
              />
            </label>
            <label>
              <input
                type="checkbox"
                checked={settings.antiraid_enabled}
                onChange={(e) => patch({ antiraid_enabled: e.target.checked })}
              />{' '}
              Anti-Raid aktiv
            </label>
            <label>
              Mindest-Accountalter (Tage):
              <input
                type="number"
                min={0}
                value={settings.min_account_age_days}
                onChange={(e) =>
                  patch({ min_account_age_days: Number(e.target.value) })
                }
                className="input short"
              />
            </label>
            <label>
              Max. Beitritte/Stunde:
              <input
                type="number"
                min={0}
                value={settings.max_joins_per_hour}
                onChange={(e) =>
                  patch({ max_joins_per_hour: Number(e.target.value) })
                }
                className="input short"
              />
            </label>
            <label>
              Auto-Aktion:
              <select
                value={settings.autoaction}
                onChange={(e) => patch({ autoaction: e.target.value })}
                className="select"
              >
                {AUTO_ACTIONS.map((a) => (
                  <option key={a} value={a}>
                    {a}
                  </option>
                ))}
              </select>
            </label>
          </div>

          <h3>Link-Whitelist</h3>
          <div className="chips">
            {settings.link_whitelist.map((domain) => (
              <span key={domain} className="chip">
                {domain}
                <button
                  className="chip-remove"
                  onClick={() =>
                    patch({
                      link_whitelist: settings.link_whitelist.filter(
                        (d) => d !== domain,
                      ),
                    })
                  }
                >
                  ×
                </button>
              </span>
            ))}
          </div>
          <div className="row">
            <input
              value={whitelistInput}
              onChange={(e) => setWhitelistInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') addWhitelistDomain();
              }}
              placeholder="z. B. youtube.com"
              className="input"
            />
            <button className="secondary" onClick={addWhitelistDomain}>
              Hinzufügen
            </button>
          </div>

          <div className="row">
            <button className="primary" disabled={saving} onClick={onSave}>
              {saving ? 'Speichere…' : 'Einstellungen speichern'}
            </button>
            {saved && <span className="badge ok">Gespeichert ✓</span>}
          </div>
        </div>
      )}

      <div className="card">
        <div className="row tabs">
          <button
            className={logTab === 'events' ? 'primary' : 'secondary'}
            onClick={() => setLogTab('events')}
          >
            Sicherheitsereignisse
          </button>
          <button
            className={logTab === 'cases' ? 'primary' : 'secondary'}
            onClick={() => setLogTab('cases')}
          >
            Moderationsfälle
          </button>
        </div>

        {error && <p className="error">{error}</p>}

        {logTab === 'events' &&
          (events === null ? (
            <p className="muted">Lade Ereignisse…</p>
          ) : events.length === 0 ? (
            <p className="muted">Keine Sicherheitsereignisse vorhanden.</p>
          ) : (
            <table className="table">
              <thead>
                <tr>
                  <th>Zeit</th>
                  <th>Typ</th>
                  <th>Nutzer</th>
                  <th>Aktion</th>
                </tr>
              </thead>
              <tbody>
                {events.map((ev) => (
                  <tr key={ev.id}>
                    <td>{ev.created_at}</td>
                    <td>
                      <span className="badge warn">{ev.event_type}</span>
                    </td>
                    <td>{ev.user_id ?? '—'}</td>
                    <td>{ev.action_taken ?? '—'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ))}

        {logTab === 'cases' &&
          (cases === null ? (
            <p className="muted">Lade Fälle…</p>
          ) : cases.length === 0 ? (
            <p className="muted">Keine Moderationsfälle vorhanden.</p>
          ) : (
            <table className="table">
              <thead>
                <tr>
                  <th>#</th>
                  <th>Typ</th>
                  <th>Ziel</th>
                  <th>Mod</th>
                  <th>Grund</th>
                  <th>Status</th>
                  <th>Zeit</th>
                </tr>
              </thead>
              <tbody>
                {cases.map((c) => (
                  <tr key={c.id}>
                    <td>{c.id}</td>
                    <td>
                      <span className="badge">{c.case_type}</span>
                    </td>
                    <td>{c.target_user_id}</td>
                    <td>{c.mod_user_id}</td>
                    <td>{c.reason ?? '—'}</td>
                    <td>
                      <span className={c.active ? 'badge warn' : 'badge ok'}>
                        {c.active ? 'Aktiv' : 'Aufgehoben'}
                      </span>
                    </td>
                    <td>{c.created_at}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ))}
      </div>
    </div>
  );
}

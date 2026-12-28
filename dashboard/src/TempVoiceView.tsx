import { useCallback, useEffect, useState } from 'react';
import {
  getServers,
  getTempVoiceSettings,
  saveTempVoiceSettings,
  getTempVoiceTriggers,
  addTempVoiceTrigger,
  removeTempVoiceTrigger,
  createTempVoicePreset,
  deleteTempVoicePreset,
  getTempVoiceLogs,
  getTempVoiceStats,
} from './api';
import type {
  ServerInfo,
  TempVoiceSettings,
  TempVoiceTrigger,
  TempVoicePreset,
  TempVoiceLog,
  TempVoiceStats,
} from './api';

type Section = 'stats' | 'config' | 'triggers' | 'presets' | 'logs';

const SECTIONS: { id: Section; label: string }[] = [
  { id: 'stats', label: 'Übersicht' },
  { id: 'config', label: 'Konfiguration' },
  { id: 'triggers', label: 'Join-to-Create' },
  { id: 'presets', label: 'Presets' },
  { id: 'logs', label: 'Protokoll' },
];

/**
 * Temp voice system dashboard (Phase 6 extension).
 *
 * Server-scoped overview (statistics), configuration (enable/disable,
 * template, limits, automation), join-to-create trigger channels, channel
 * presets and the audit log. All access is enforced server-side (RBAC).
 */
export default function TempVoiceView() {
  const [servers, setServers] = useState<ServerInfo[] | null>(null);
  const [guildId, setGuildId] = useState<string>('');
  const [section, setSection] = useState<Section>('stats');

  const [settings, setSettings] = useState<TempVoiceSettings | null>(null);
  const [triggers, setTriggers] = useState<TempVoiceTrigger[] | null>(null);
  const [presets, setPresets] = useState<TempVoicePreset[] | null>(null);
  const [logs, setLogs] = useState<TempVoiceLog[] | null>(null);
  const [stats, setStats] = useState<TempVoiceStats | null>(null);

  const [triggerInput, setTriggerInput] = useState('');
  const [presetName, setPresetName] = useState('');
  const [presetTemplate, setPresetTemplate] = useState('🔊 %user%');
  const [presetLimit, setPresetLimit] = useState(0);

  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);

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

  // Load everything for the selected guild.
  const reload = useCallback(async () => {
    if (!guildId) return;
    setError(null);
    try {
      const [cfg, trig, statsData] = await Promise.all([
        getTempVoiceSettings(guildId),
        getTempVoiceTriggers(guildId),
        getTempVoiceStats(guildId),
      ]);
      setSettings(cfg.settings);
      setTriggers(trig.triggers);
      setPresets(trig.presets);
      setStats(statsData);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [guildId]);

  useEffect(() => {
    void reload();
  }, [reload]);

  // Logs are loaded lazily when the section is opened.
  useEffect(() => {
    if (section !== 'logs' || !guildId) return;
    let cancelled = false;
    void (async () => {
      try {
        const data = await getTempVoiceLogs(guildId);
        if (!cancelled) setLogs(data.logs);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [section, guildId]);

  function patch(partial: Partial<TempVoiceSettings>) {
    setSettings((prev) => (prev ? { ...prev, ...partial } : prev));
  }

  async function onSaveSettings() {
    if (!settings) return;
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      await saveTempVoiceSettings(guildId, settings);
      setSaved(true);
      setTimeout(() => setSaved(false), 3000);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onAddTrigger() {
    const channelId = triggerInput.trim();
    if (!channelId || busy) return;
    setBusy(true);
    setError(null);
    try {
      await addTempVoiceTrigger(guildId, channelId, null);
      setTriggerInput('');
      await reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onRemoveTrigger(channelId: string) {
    setBusy(true);
    setError(null);
    try {
      await removeTempVoiceTrigger(guildId, channelId);
      await reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onCreatePreset() {
    const name = presetName.trim();
    if (!name || busy) return;
    setBusy(true);
    setError(null);
    try {
      await createTempVoicePreset(guildId, {
        name,
        template_name: presetTemplate,
        user_limit: presetLimit,
        visible: true,
      });
      setPresetName('');
      await reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function onDeletePreset(presetId: number) {
    setBusy(true);
    setError(null);
    try {
      await deleteTempVoicePreset(guildId, presetId);
      await reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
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

  return (
    <div>
      <div className="card">
        <h2>Server</h2>
        <select
          value={guildId}
          onChange={(e) => {
            setGuildId(e.target.value);
            setLogs(null);
          }}
          className="select"
        >
          {servers.map((s) => (
            <option key={s.guild_id} value={s.guild_id}>
              {s.name ?? `Server ${s.guild_id}`}
            </option>
          ))}
        </select>
      </div>

      <div className="card">
        <div className="tabs">
          {SECTIONS.map((s) => (
            <button
              key={s.id}
              className={section === s.id ? 'tab active' : 'tab'}
              onClick={() => setSection(s.id)}
            >
              {s.label}
            </button>
          ))}
        </div>
      </div>

      {error && <div className="card error">{error}</div>}

      {section === 'stats' && stats && (
        <div className="card">
          <h2>Übersicht</h2>
          <div className="grid">
            <div className="tile">
              <h3>Aktive Kanäle</h3>
              <p>{stats.active_channels}</p>
            </div>
            <div className="tile">
              <h3>Kanäle erstellt</h3>
              <p>{stats.total_created}</p>
            </div>
            <div className="tile">
              <h3>Kanäle gelöscht</h3>
              <p>{stats.total_deleted}</p>
            </div>
            <div className="tile">
              <h3>Ø Lebensdauer</h3>
              <p>
                {stats.avg_lifetime_s !== null
                  ? `${Math.round(stats.avg_lifetime_s)} s`
                  : '–'}
              </p>
            </div>
            <div className="tile">
              <h3>Aktive Besitzer</h3>
              <p>{stats.unique_owners}</p>
            </div>
          </div>
          {stats.top_owners.length > 0 && (
            <>
              <h3>Aktivste Benutzer</h3>
              <table className="table">
                <thead>
                  <tr>
                    <th>Benutzer-ID</th>
                    <th>Kanäle</th>
                  </tr>
                </thead>
                <tbody>
                  {stats.top_owners.map((o) => (
                    <tr key={o.user_id}>
                      <td>{o.user_id}</td>
                      <td>{o.channels}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </>
          )}
        </div>
      )}

      {section === 'config' && settings && (
        <div className="card">
          <h2>Konfiguration</h2>
          <div className="form-grid">
            <label>
              <input
                type="checkbox"
                checked={settings.enabled}
                onChange={(e) => patch({ enabled: e.target.checked })}
              />{' '}
              TempVoice-System aktiv
            </label>
            <label>
              Kanalname-Template (%user%):
              <input
                value={settings.template_name}
                onChange={(e) => patch({ template_name: e.target.value })}
                className="input"
              />
            </label>
            <label>
              Standard-Benutzerlimit (0 = offen):
              <input
                type="number"
                min={0}
                max={99}
                value={settings.user_limit}
                onChange={(e) => patch({ user_limit: Number(e.target.value) })}
                className="input short"
              />
            </label>
            <label>
              Ziel-Kategorie-ID (leer = wie Trigger):
              <input
                value={settings.category_id ?? ''}
                onChange={(e) =>
                  patch({ category_id: e.target.value.trim() || null })
                }
                className="input"
                placeholder="z. B. 1234567890123456789"
              />
            </label>
            <label>
              Löschverzögerung (Sek.):
              <input
                type="number"
                min={10}
                max={3600}
                value={settings.delete_delay_s}
                onChange={(e) =>
                  patch({ delete_delay_s: Number(e.target.value) })
                }
                className="input short"
              />
            </label>
            <label>
              AFK-Timeout (Sek., 0 = aus):
              <input
                type="number"
                min={0}
                max={3600}
                value={settings.afk_timeout_s}
                onChange={(e) =>
                  patch({ afk_timeout_s: Number(e.target.value) })
                }
                className="input short"
              />
            </label>
            <label>
              Cooldown (Sek.):
              <input
                type="number"
                min={0}
                max={3600}
                value={settings.cooldown_s}
                onChange={(e) => patch({ cooldown_s: Number(e.target.value) })}
                className="input short"
              />
            </label>
            <label>
              <input
                type="checkbox"
                checked={settings.auto_transfer}
                onChange={(e) => patch({ auto_transfer: e.target.checked })}
              />{' '}
              Besitzerwechsel automatisch
            </label>
          </div>
          <button
            className="button primary"
            onClick={() => void onSaveSettings()}
            disabled={busy}
          >
            {busy ? 'Speichere…' : 'Einstellungen speichern'}
          </button>
          {saved && <p className="ok small">Gespeichert ✓</p>}
        </div>
      )}

      {section === 'triggers' && triggers && (
        <div className="card">
          <h2>Join-to-Create-Kanäle</h2>
          <p className="muted small">
            Wer diesen Sprachkanal betritt, erhält automatisch einen eigenen
            temporären Kanal.
          </p>
          {triggers.length === 0 && <p className="muted">Noch keine Kanäle.</p>}
          <ul className="list">
            {triggers.map((t) => (
              <li key={t.channel_id}>
                <span className="mono">{t.channel_id}</span>
                <button
                  className="button small danger"
                  onClick={() => void onRemoveTrigger(t.channel_id)}
                  disabled={busy}
                >
                  Entfernen
                </button>
              </li>
            ))}
          </ul>
          <div className="form-row">
            <input
              value={triggerInput}
              onChange={(e) => setTriggerInput(e.target.value)}
              className="input"
              placeholder="Kanal-ID einfügen…"
            />
            <button
              className="button primary"
              onClick={() => void onAddTrigger()}
              disabled={busy || !triggerInput.trim()}
            >
              Hinzufügen
            </button>
          </div>
        </div>
      )}

      {section === 'presets' && presets && (
        <div className="card">
          <h2>Kanal-Presets</h2>
          <table className="table">
            <thead>
              <tr>
                <th>Name</th>
                <th>Template</th>
                <th>Limit</th>
                <th>Typ</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              {presets.map((p) => (
                <tr key={p.id}>
                  <td>{p.name}</td>
                  <td className="mono">{p.template_name}</td>
                  <td>{p.user_limit === 0 ? '∞' : p.user_limit}</td>
                  <td>
                    <span className={p.builtin ? 'badge muted' : 'badge'}>
                      {p.builtin ? 'System' : 'Eigens'}
                    </span>
                  </td>
                  <td>
                    {!p.builtin && (
                      <button
                        className="button small danger"
                        onClick={() => void onDeletePreset(p.id)}
                        disabled={busy}
                      >
                        Löschen
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>

          <h3>Eigenes Preset erstellen</h3>
          <div className="form-grid">
            <label>
              Name:
              <input
                value={presetName}
                onChange={(e) => setPresetName(e.target.value)}
                className="input"
                placeholder="z. B. Anime-Raum"
              />
            </label>
            <label>
              Template (%user%):
              <input
                value={presetTemplate}
                onChange={(e) => setPresetTemplate(e.target.value)}
                className="input"
              />
            </label>
            <label>
              Benutzerlimit:
              <input
                type="number"
                min={0}
                max={99}
                value={presetLimit}
                onChange={(e) => setPresetLimit(Number(e.target.value))}
                className="input short"
              />
            </label>
          </div>
          <button
            className="button primary"
            onClick={() => void onCreatePreset()}
            disabled={busy || !presetName.trim()}
          >
            Preset erstellen
          </button>
        </div>
      )}

      {section === 'logs' && (
        <div className="card">
          <h2>Protokoll</h2>
          {!logs && <p className="muted">Lade Protokoll…</p>}
          {logs && logs.length === 0 && (
            <p className="muted">Noch keine Einträge.</p>
          )}
          {logs && logs.length > 0 && (
            <table className="table">
              <thead>
                <tr>
                  <th>Zeit</th>
                  <th>Aktion</th>
                  <th>Kanal</th>
                  <th>Akteur</th>
                </tr>
              </thead>
              <tbody>
                {logs.map((l) => (
                  <tr key={l.id}>
                    <td className="small">{l.created_at.replace('T', ' ').slice(0, 19)}</td>
                    <td>{l.action}</td>
                    <td className="mono small">{l.channel_id}</td>
                    <td className="mono small">{l.actor_id}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
    </div>
  );
}

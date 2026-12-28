import { useCallback, useEffect, useState } from 'react';
import {
  createApiKey,
  getApiKeys,
  revokeApiKey,
  VALID_SCOPES,
} from './api';
import type { ApiKeyInfo } from './api';

/**
 * API key management (Phase 8, spec §8/§13) – bot owner only.
 *
 * The plaintext key is displayed exactly once after creation; the server
 * stores only its SHA-256 hash.
 */
export default function ApiKeysView() {
  const [keys, setKeys] = useState<ApiKeyInfo[] | null>(null);
  const [scopes, setScopes] = useState<string[]>([...VALID_SCOPES]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [freshKey, setFreshKey] = useState<string | null>(null);

  // New-key form state.
  const [name, setName] = useState('');
  const [selected, setSelected] = useState<string[]>([]);
  const [days, setDays] = useState('');

  const load = useCallback(async () => {
    try {
      const data = await getApiKeys();
      setKeys(data.keys);
      setScopes(data.valid_scopes);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const body: { name: string; scopes: string[]; expires_in_days?: number } = {
        name,
        scopes: selected,
      };
      const d = Number(days);
      if (days && Number.isFinite(d) && d > 0) body.expires_in_days = d;
      const res = await createApiKey(body);
      setFreshKey(res.key);
      setName('');
      setSelected([]);
      setDays('');
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function revoke(k: ApiKeyInfo) {
    setBusy(true);
    setError(null);
    try {
      await revokeApiKey(k.id);
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  if (error && !keys) {
    return (
      <div className="card error">
        <h2>API-Schlüssel</h2>
        <p>
          {error} – nur der Bot-Besitzer darf Schlüssel verwalten.
        </p>
      </div>
    );
  }

  return (
    <div className="stack">
      {freshKey && (
        <div className="card success">
          <h2>🔑 Neuer Schlüssel</h2>
          <p>
            <strong>Wichtig:</strong> Jetzt kopieren – der Schlüssel wird nur
            einmal angezeigt und nie wieder!
          </p>
          <code className="secret">{freshKey}</code>
          <p>
            <button className="secondary" onClick={() => setFreshKey(null)}>
              Verstanden
            </button>
          </p>
        </div>
      )}

      <div className="card">
        <h2>Neuen Schlüssel erstellen</h2>
        <form onSubmit={submit} className="stack">
          <label>
            Name
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="z. B. Stats-Bot" required
              maxLength={100}
            />
          </label>
          <div>
            <span>Berechtigungen (Scopes)</span>
            <div className="chip-row">
              {scopes.map((s) => (
                <button
                  key={s}
                  type="button"
                  className={selected.includes(s) ? 'chip on' : 'chip'}
                  onClick={() =>
                    setSelected((prev) =>
                      prev.includes(s)
                        ? prev.filter((x) => x !== s)
                        : [...prev, s],
                    )
                  }
                >
                  {s}
                </button>
              ))}
            </div>
          </div>
          <label>
            Gültigkeit in Tagen (leer = unbegrenzt)
            <input
              value={days}
              onChange={(e) => setDays(e.target.value.replace(/\D/g, ''))}
              placeholder="z. B. 90"
              inputMode="numeric"
            />
          </label>
          <button className="primary" disabled={busy || selected.length === 0}>
            Schlüssel erstellen
          </button>
        </form>
      </div>

      <div className="card">
        <h2>Vorhandene Schlüssel</h2>
        {!keys ? (
          <p>Lade…</p>
        ) : keys.length === 0 ? (
          <p>Noch keine Schlüssel – erstelle oben einen.</p>
        ) : (
          <table className="table">
            <thead>
              <tr>
                <th>Name</th>
                <th>Scopes</th>
                <th>Gültig bis</th>
                <th>Zuletzt genutzt</th>
                <th>Status</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              {keys.map((k) => (
                <tr key={k.id}>
                  <td>
                    <strong>{k.name}</strong>
                  </td>
                  <td>
                    {k.scopes.map((s) => (
                      <span key={s} className="chip mini">
                        {s}
                      </span>
                    ))}
                  </td>
                  <td>{k.expires_at ?? 'unbegrenzt'}</td>
                  <td>{k.last_used_at ?? '—'}</td>
                  <td>
                    {k.revoked_at ? (
                      <span className="badge warn">Widerrufen</span>
                    ) : (
                      <span className="badge ok">Aktiv</span>
                    )}
                  </td>
                  <td>
                    {!k.revoked_at && (
                      <button
                        className="danger secondary"
                        disabled={busy}
                        onClick={() => revoke(k)}
                      >
                        Widerrufen
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      {error && <p className="error">{error}</p>}

      <div className="card muted small">
        Externe API: <code>/api/v1/external/v1/*</code> mit Header{' '}
        <code>X-API-Key</code>. WebSocket:{' '}
        <code>/api/v1/external/v1/ws?key=&lt;schlüssel&gt;</code>. Details in{' '}
        <code>docs/api.md</code>.
      </div>
    </div>
  );
}

import { useCallback, useEffect, useState } from 'react';
import { getCommunity, getServers } from './api';
import type { CommunityOverview, ServerInfo } from './api';

/**
 * Community overview (Phase 6 dashboard integration).
 *
 * Server-scoped read-only view of XP & leaderboard, giveaways, polls and
 * the role-reward configuration. All data is enforced server-side via RBAC.
 */
export default function CommunityView() {
  const [servers, setServers] = useState<ServerInfo[] | null>(null);
  const [guildId, setGuildId] = useState<string>('');
  const [data, setData] = useState<CommunityOverview | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const d = await getServers();
        if (cancelled) return;
        const accessible = d.servers.filter((s) => s.enabled || d.is_owner);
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

  const load = useCallback(async (id: string) => {
    setError(null);
    setData(null);
    try {
      setData(await getCommunity(id));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    if (guildId) void load(guildId);
  }, [guildId, load]);

  if (error && !servers) {
    return (
      <div className="card error">
        <h2>Community</h2>
        <p>{error}</p>
      </div>
    );
  }
  if (!servers) return <div className="card">Lade Server…</div>;
  if (servers.length === 0) {
    return (
      <div className="card">
        <h2>Community</h2>
        <p>Keine zugänglichen Server. Aktiviere zuerst einen Server.</p>
      </div>
    );
  }

  return (
    <div className="stack">
      <div className="card">
        <label>
          Server
          <select value={guildId} onChange={(e) => setGuildId(e.target.value)}>
            {servers.map((s) => (
              <option key={s.guild_id} value={s.guild_id}>
                {s.name ?? s.guild_id}
              </option>
            ))}
          </select>
        </label>
      </div>

      {!data ? (
        <div className="card">
          {error ? <span className="error">{error}</span> : 'Lade Community-Daten…'}
        </div>
      ) : (
        <>
          <div className="grid">
            <div className="tile">
              <h3>XP-System</h3>
              <p>
                {data.xp.enabled ? '✅ aktiv' : '⛔ deaktiviert'} ·{' '}
                {data.xp.members_with_xp} Mitglieder mit XP
              </p>
            </div>
            <div className="tile">
              <h3>Laufende Giveaways</h3>
              <p>{data.giveaways.filter((g) => g.status === 'active').length}</p>
            </div>
            <div className="tile">
              <h3>Aktive Umfragen</h3>
              <p>{data.polls.filter((p) => p.status === 'active').length}</p>
            </div>
            <div className="tile">
              <h3>Belohnungsrollen</h3>
              <p>
                {data.roles.rewards.length} Level · {data.roles.reaction.length} Reaction
              </p>
            </div>
          </div>

          <div className="card">
            <h2>🏆 XP-Rangliste (Top 10)</h2>
            {data.xp.leaderboard.length === 0 ? (
              <p className="muted">Noch niemand hat XP gesammelt.</p>
            ) : (
              <table className="table">
                <thead>
                  <tr>
                    <th>#</th>
                    <th>Nutzer</th>
                    <th>Level</th>
                    <th>XP</th>
                  </tr>
                </thead>
                <tbody>
                  {data.xp.leaderboard.map((row, i) => (
                    <tr key={row.user_id}>
                      <td>{i + 1}</td>
                      <td>{row.user_id}</td>
                      <td>{row.level}</td>
                      <td>{row.xp}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <p className="muted small">
              XP pro Nachricht: {data.xp.min}–{data.xp.max} · Cooldown {data.xp.cooldown_s}s ·
              Voice-XP: {data.xp.voice_enabled ? 'an' : 'aus'}
            </p>
          </div>

          <div className="card">
            <h2>🎁 Giveaways</h2>
            {data.giveaways.length === 0 ? (
              <p className="muted">
                Keine Giveaways (starte mit <code>/giveaway</code>).
              </p>
            ) : (
              <table className="table">
                <thead>
                  <tr>
                    <th>Preis</th>
                    <th>Teilnehmer</th>
                    <th>Endet</th>
                    <th>Status</th>
                  </tr>
                </thead>
                <tbody>
                  {data.giveaways.map((g) => (
                    <tr key={g.id}>
                      <td>{g.prize}</td>
                      <td>{g.entries}</td>
                      <td>{g.ends_at}</td>
                      <td>
                        <span
                          className={
                            g.status === 'active'
                              ? 'badge ok'
                              : g.status === 'ended'
                                ? 'badge muted'
                                : 'badge warn'
                          }
                        >
                          {g.status === 'active'
                            ? 'Aktiv'
                            : g.status === 'ended'
                              ? 'Beendet'
                              : 'Abgebrochen'}
                        </span>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>

          <div className="card">
            <h2>📊 Umfragen</h2>
            {data.polls.length === 0 ? (
              <p className="muted">
                Keine Umfragen (erstelle mit <code>/poll</code>).
              </p>
            ) : (
              <table className="table">
                <thead>
                  <tr>
                    <th>Frage</th>
                    <th>Optionen</th>
                    <th>Stimmen</th>
                    <th>Status</th>
                  </tr>
                </thead>
                <tbody>
                  {data.polls.map((p) => (
                    <tr key={p.id}>
                      <td>{p.question}</td>
                      <td>{p.options.join(' · ')}</td>
                      <td>{p.votes}</td>
                      <td>
                        <span className={p.status === 'active' ? 'badge ok' : 'badge muted'}>
                          {p.status === 'active' ? 'Aktiv' : 'Beendet'}
                        </span>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>

          <div className="card">
            <h2>🎭 Rollen</h2>
            {data.roles.rewards.length === 0 &&
            data.roles.reaction.length === 0 &&
            !data.roles.autorole ? (
              <p className="muted">
                Keine Rollen-Konfiguration – setze mit <code>/autorole</code> und{' '}
                <code>/reactions-role</code>.
              </p>
            ) : (
              <ul>
                {data.roles.autorole && (
                  <li>
                    Auto-Rolle: <code>{data.roles.autorole}</code>
                  </li>
                )}
                {data.roles.rewards.map((r) => (
                  <li key={r.level}>
                    Level {r.level} → Rolle <code>{r.role_id}</code>
                  </li>
                ))}
                {data.roles.reaction.map((r) => (
                  <li key={r.id}>
                    {r.emoji} → Rolle <code>{r.role_id}</code>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </>
      )}
    </div>
  );
}

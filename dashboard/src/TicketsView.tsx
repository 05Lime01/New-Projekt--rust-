import { useEffect, useState } from 'react';
import { getServers, getTickets, getTicketDetail } from './api';
import type { ServerInfo, TicketInfo, TicketStats, TicketDetailResponse } from './api';

type StatusFilter = 'all' | 'open' | 'claimed' | 'closed';

const STATUS_LABELS: Record<string, string> = {
  open: 'Offen',
  claimed: 'In Bearbeitung',
  closed: 'Geschlossen',
};

const PRIORITY_LABELS: Record<string, string> = {
  low: 'Niedrig',
  medium: 'Mittel',
  high: 'Hoch',
  urgent: 'Dringend',
};

function priorityClass(priority: string): string {
  switch (priority) {
    case 'urgent':
      return 'badge danger';
    case 'high':
      return 'badge warn';
    default:
      return 'badge';
  }
}

/**
 * Ticket management view (Phase 5).
 *
 * Lets the user pick a server they have access to, browse its tickets with
 * status statistics and inspect one ticket (notes, escalations). All access
 * is enforced server-side (RBAC).
 */
export default function TicketsView() {
  const [servers, setServers] = useState<ServerInfo[] | null>(null);
  const [guildId, setGuildId] = useState<string>('');
  const [statusFilter, setStatusFilter] = useState<StatusFilter>('all');
  const [tickets, setTickets] = useState<TicketInfo[] | null>(null);
  const [stats, setStats] = useState<TicketStats | null>(null);
  const [selected, setSelected] = useState<TicketInfo | null>(null);
  const [detail, setDetail] = useState<TicketDetailResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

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

  // Load the ticket list whenever server or filter changes.
  useEffect(() => {
    if (!guildId) return;
    let cancelled = false;
    setTickets(null);
    setDetail(null);
    setError(null);
    void (async () => {
      try {
        const data = await getTickets(
          guildId,
          statusFilter === 'all' ? undefined : statusFilter,
        );
        if (cancelled) return;
        setTickets(data.tickets);
        setStats(data.stats);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [guildId, statusFilter]);

  // Load the detail view for the selected ticket.
  useEffect(() => {
    if (!guildId || !selected) {
      setDetail(null);
      return;
    }
    let cancelled = false;
    void (async () => {
      try {
        const data = await getTicketDetail(guildId, selected.id);
        if (!cancelled) setDetail(data);
      } catch (e) {
        if (!cancelled) setError(e instanceof Error ? e.message : String(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [guildId, selected]);

  if (servers === null) {
    return <div className="card">Lade Server…</div>;
  }
  if (servers.length === 0) {
    return (
      <div className="card">
        Keine Server verfügbar. Du hast (noch) keinen Zugriff auf einen Server.
      </div>
    );
  }

  return (
    <div>
      {error && <div className="card error">{error}</div>}

      <div className="toolbar">
        <select
          value={guildId}
          onChange={(e) => {
            setGuildId(e.target.value);
            setSelected(null);
          }}
        >
          {servers.map((s) => (
            <option key={s.guild_id} value={s.guild_id}>
              {s.name ?? s.guild_id}
            </option>
          ))}
        </select>
        <select
          value={statusFilter}
          onChange={(e) => setStatusFilter(e.target.value as StatusFilter)}
        >
          <option value="all">Alle Status</option>
          <option value="open">Offen</option>
          <option value="claimed">In Bearbeitung</option>
          <option value="closed">Geschlossen</option>
        </select>
        <button
          className="secondary"
          onClick={() => setGuildId(guildId)}
          title="Neu laden"
        >
          ↻
        </button>
      </div>

      {stats && (
        <div className="grid">
          <div className="tile">
            <h3>Offen</h3>
            <p>{stats.open}</p>
          </div>
          <div className="tile">
            <h3>In Bearbeitung</h3>
            <p>{stats.claimed}</p>
          </div>
          <div className="tile">
            <h3>Geschlossen</h3>
            <p>{stats.closed}</p>
          </div>
          <div className="tile">
            <h3>Ø Bewertung</h3>
            <p>
              {stats.average_rating !== null
                ? `${stats.average_rating.toFixed(2)} ★`
                : '–'}
            </p>
          </div>
        </div>
      )}

      <div className="split">
        <div className="card table-card">
          <table className="table">
            <thead>
              <tr>
                <th>#</th>
                <th>Betreff</th>
                <th>Kategorie</th>
                <th>Status</th>
                <th>Priorität</th>
                <th>Bewertung</th>
              </tr>
            </thead>
            <tbody>
              {tickets === null && (
                <tr>
                  <td colSpan={6} className="muted">
                    Lade Tickets…
                  </td>
                </tr>
              )}
              {tickets?.length === 0 && (
                <tr>
                  <td colSpan={6} className="muted">
                    Keine Tickets gefunden.
                  </td>
                </tr>
              )}
              {tickets?.map((t) => (
                <tr
                  key={t.id}
                  className={selected?.id === t.id ? 'selected' : ''}
                  onClick={() => setSelected(t)}
                >
                  <td>{t.number}</td>
                  <td>{t.subject}</td>
                  <td>{t.category_name ?? '–'}</td>
                  <td>
                    <span
                      className={
                        t.status === 'closed'
                          ? 'badge'
                          : t.status === 'claimed'
                            ? 'badge warn'
                            : 'badge ok'
                      }
                    >
                      {STATUS_LABELS[t.status] ?? t.status}
                    </span>
                  </td>
                  <td>
                    <span className={priorityClass(t.priority)}>
                      {PRIORITY_LABELS[t.priority] ?? t.priority}
                    </span>
                  </td>
                  <td>{t.rating !== null ? `${t.rating} ★` : '–'}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <div className="card detail-card">
          {selected === null ? (
            <p className="muted">
              Wähle ein Ticket aus der Liste, um Details, Notizen und
              Eskalationen zu sehen.
            </p>
          ) : detail === null || detail.ticket.id !== selected.id ? (
            <p className="muted">Lade Details…</p>
          ) : (
            <>
              <h3>
                Ticket #{detail.ticket.number}: {detail.ticket.subject}
              </h3>
              <dl className="detail-list">
                <dt>Status</dt>
                <dd>
                  {STATUS_LABELS[detail.ticket.status] ?? detail.ticket.status}
                </dd>
                <dt>Priorität</dt>
                <dd>{PRIORITY_LABELS[detail.ticket.priority] ?? detail.ticket.priority}</dd>
                <dt>Kategorie</dt>
                <dd>{detail.ticket.category_name ?? detail.ticket.category_id}</dd>
                <dt>Erstellt von</dt>
                <dd>{detail.ticket.creator_id}</dd>
                {detail.ticket.assigned_to && (
                  <>
                    <dt>Bearbeiter</dt>
                    <dd>{detail.ticket.assigned_to}</dd>
                  </>
                )}
                {detail.ticket.rating !== null && (
                  <>
                    <dt>Bewertung</dt>
                    <dd>{detail.ticket.rating} ★</dd>
                  </>
                )}
                {detail.ticket.claimed_at && (
                  <>
                    <dt>In Bearbeitung seit</dt>
                    <dd>{new Date(detail.ticket.claimed_at).toLocaleString('de-DE')}</dd>
                  </>
                )}
                {detail.ticket.closed_at && (
                  <>
                    <dt>Geschlossen</dt>
                    <dd>{new Date(detail.ticket.closed_at).toLocaleString('de-DE')}</dd>
                  </>
                )}
              </dl>

              <h4>Interne Notizen</h4>
              {detail.notes.length === 0 ? (
                <p className="muted">Keine Notizen.</p>
              ) : (
                <ul className="note-list">
                  {detail.notes.map((n, i) => (
                    <li key={i}>
                      <strong>{n.author_id}</strong>{' '}
                      <span className="muted">
                        ({new Date(n.created_at).toLocaleString('de-DE')})
                      </span>
                      <div>{n.content}</div>
                    </li>
                  ))}
                </ul>
              )}

              <h4>Eskalationen</h4>
              {detail.escalations.length === 0 ? (
                <p className="muted">Keine Eskalationen.</p>
              ) : (
                <ul className="note-list">
                  {detail.escalations.map((e, i) => (
                    <li key={i}>
                      <strong>{e.reason}</strong>{' '}
                      <span className="muted">
                        (von {e.escalated_by},{' '}
                        {new Date(e.created_at).toLocaleString('de-DE')})
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}

import { useEffect, useState } from 'react';
import { claimLoginToken, getSession, getHealth, startLogin } from './api';
import type { SessionInfo, HealthInfo } from './api';
import ServersView from './ServersView';
import SecurityView from './SecurityView';
import TicketsView from './TicketsView';
import TempVoiceView from './TempVoiceView';
import SystemView from './SystemView';
import ApiKeysView from './ApiKeysView';
import CommunityView from './CommunityView';

type View = 'loading' | 'login' | 'dashboard' | 'error';
type Tab =
  | 'overview'
  | 'servers'
  | 'security'
  | 'tickets'
  | 'tempvoice'
  | 'system'
  | 'apikeys'
  | 'community';

export default function App() {
  const [view, setView] = useState<View>('loading');
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [health, setHealth] = useState<HealthInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>('overview');

  useEffect(() => {
    let cancelled = false;

    async function load() {
      try {
        // Exchange a one-time `#login=<token>` fragment (from the OAuth2
        // callback redirect) for the HttpOnly session cookie before asking
        // for the session.
        await claimLoginToken();
        const [sess, healthInfo] = await Promise.all([getSession(), getHealth()]);
        if (cancelled) return;
        setHealth(healthInfo);
        if (sess) {
          setSession(sess);
          setView('dashboard');
        } else {
          setView('login');
        }
      } catch (e) {
        if (cancelled) return;
        setError(e instanceof Error ? e.message : String(e));
        setView('error');
      }
    }

    void load();
    return () => {
      cancelled = true;
    };
  }, []);

  if (view === 'loading') {
    return (
      <div className="center">
        <div className="card">Lade Dashboard…</div>
      </div>
    );
  }

  if (view === 'error') {
    return (
      <div className="center">
        <div className="card error">
          <h2>Verbindungsfehler</h2>
          <p>{error}</p>
          <p className="muted">Ist der Bot-Server erreichbar?</p>
        </div>
      </div>
    );
  }

  if (view === 'login') {
    return (
      <div className="center">
        <div className="card">
          <h1>🤖 Discord Bot Dashboard</h1>
          <p>Melde dich mit deinem Discord-Account an.</p>
          <button className="primary" onClick={startLogin}>
            Mit Discord anmelden
          </button>
          {health && <p className="muted">Server: {health.status} · v{health.version}</p>}
        </div>
      </div>
    );
  }

  return (
    <div className="layout">
      <aside className="sidebar">
        <div className="brand">🤖 Bot Dashboard</div>
        <nav>
          <a
            href="#"
            className={tab === 'overview' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('overview');
            }}
          >
            Übersicht
          </a>
          <a
            href="#"
            className={tab === 'servers' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('servers');
            }}
          >
            Server
          </a>
          <a
            href="#"
            className={tab === 'security' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('security');
            }}
          >
            Sicherheit
          </a>
          <a
            href="#"
            className={tab === 'tickets' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('tickets');
            }}
          >
            Tickets
          </a>
          <a
            href="#"
            className={tab === 'tempvoice' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('tempvoice');
            }}
          >
            TempVoice
          </a>
          <a
            href="#"
            className={tab === 'system' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('system');
            }}
          >
            System
          </a>
          <a
            href="#"
            className={tab === 'apikeys' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('apikeys');
            }}
          >
            API-Keys
          </a>
          <a
            href="#"
            className={tab === 'community' ? 'active' : ''}
            onClick={(e) => {
              e.preventDefault();
              setTab('community');
            }}
          >
            Community
          </a>
        </nav>
        <div className="user">
          {session?.avatar_hash && (
            <img
              className="avatar"
              src={`https://cdn.discordapp.com/avatars/${session.discord_user_id}/${session.avatar_hash}.png?size=64`}
              alt=""
            />
          )}
          <span>{session?.username}</span>
        </div>
      </aside>
      <main>
        {tab === 'servers' ? (
          <>
            <h1>Server</h1>
            <ServersView />
          </>
        ) : tab === 'security' ? (
          <>
            <h1>Sicherheit & Moderation</h1>
            <SecurityView />
          </>
        ) : tab === 'tickets' ? (
          <>
            <h1>Tickets</h1>
            <TicketsView />
          </>
        ) : tab === 'tempvoice' ? (
          <>
            <h1>TempVoice</h1>
            <TempVoiceView />
          </>
        ) : tab === 'system' ? (
          <>
            <h1>System & Monitoring</h1>
            <SystemView />
          </>
        ) : tab === 'apikeys' ? (
          <>
            <h1>API-Schlüssel</h1>
            <ApiKeysView />
          </>
        ) : tab === 'community' ? (
          <>
            <h1>Community</h1>
            <CommunityView />
          </>
        ) : (
          <>
            <h1>Übersicht</h1>
        <div className="grid">
          <div className="tile">
            <h3>Angemeldet als</h3>
            <p>{session?.username}</p>
          </div>
          <div className="tile">
            <h3>Bot-Status</h3>
            <p className={health?.status === 'ok' ? 'ok' : 'warn'}>
              {health?.status ?? 'unbekannt'}
            </p>
          </div>
          <div className="tile">
            <h3>Datenbank</h3>
            <p className={health?.database === 'ok' ? 'ok' : 'warn'}>
              {health?.database ?? 'unbekannt'}
            </p>
          </div>
          <div className="tile">
            <h3>Version</h3>
            <p>{session?.version}</p>
          </div>
        </div>
          </>
        )}
      </main>
    </div>
  );
}
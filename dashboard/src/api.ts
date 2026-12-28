/** Minimal typed client for the Rust backend API. */

export interface SessionInfo {
  authenticated: true;
  user_id: number;
  discord_user_id: number;
  username: string;
  avatar_hash: string | null;
  version: string;
}

export interface ServerInfo {
  /** Discord snowflake – transmitted as string (exceeds JS safe integers). */
  guild_id: string;
  name: string | null;
  enabled: boolean;
  language: string;
  maintenance_mode: boolean;
  enabled_at: string | null;
  created_at: string;
}

export interface ServerListResponse {
  is_owner: boolean;
  servers: ServerInfo[];
}

/** Lists servers visible to the current user (RBAC-filtered server-side). */
export function getServers(): Promise<ServerListResponse> {
  return fetchJson<ServerListResponse>('/api/v1/servers');
}

/** Toggles dashboard maintenance mode for a server (bot owner only). */
export async function setServerMaintenance(
  guildId: string,
  maintenance: boolean,
): Promise<void> {
  const res = await fetch(`/api/v1/servers/${guildId}/maintenance`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ maintenance }),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
}

/** Enables or disables a server (bot owner only). */
export async function setServerEnabled(guildId: string, enabled: boolean): Promise<void> {
  const action = enabled ? 'enable' : 'disable';
  const res = await fetch(`/api/v1/servers/${guildId}/${action}`, {
    method: 'POST',
    credentials: 'same-origin',
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
}

export interface HealthInfo {
  status: string;
  database: string;
  version: string;
}

/** Security configuration of one guild (Phase 4). */
export interface SecuritySettings {
  antispam_enabled: boolean;
  antispam_max_msgs: number;
  antispam_interval_s: number;
  antiraid_enabled: boolean;
  min_account_age_days: number;
  max_joins_per_hour: number;
  link_whitelist: string[];
  autoaction: string;
}

export interface SecurityResponse {
  settings: SecuritySettings;
  user_whitelist: string[];
}

export interface SecurityEvent {
  id: number;
  event_type: string;
  user_id: number | null;
  action_taken: string | null;
  details: string;
  created_at: string;
}

export interface ModCase {
  id: number;
  case_type: string;
  target_user_id: number;
  mod_user_id: number;
  reason: string | null;
  active: boolean;
  expires_at: string | null;
  created_at: string;
}

/** Loads the security configuration of one guild. */
export function getSecurity(guildId: string): Promise<SecurityResponse> {
  return fetchJson<SecurityResponse>(`/api/v1/servers/${guildId}/security`);
}

/** Saves the security configuration of one guild. */
export async function saveSecurity(
  guildId: string,
  settings: SecuritySettings,
): Promise<void> {
  const res = await fetch(`/api/v1/servers/${guildId}/security`, {
    method: 'PUT',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(settings),
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
}

/** Loads recent security events of one guild (newest first). */
export async function getSecurityEvents(
  guildId: string,
): Promise<SecurityEvent[]> {
  const body = await fetchJson<{ events: SecurityEvent[] }>(
    `/api/v1/servers/${guildId}/security/events`,
  );
  return body.events;
}

/** Loads recent moderation cases of one guild (newest first). */
export async function getModCases(guildId: string): Promise<ModCase[]> {
  const body = await fetchJson<{ cases: ModCase[] }>(
    `/api/v1/servers/${guildId}/moderation/cases`,
  );
  return body.cases;
}

async function fetchJson<T>(url: string): Promise<T> {
  const res = await fetch(url, { credentials: 'same-origin' });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status}`);
  }
  return (await res.json()) as T;
}

/** Returns session info or `null` when not authenticated (401). */
export async function getSession(): Promise<SessionInfo | null> {
  const res = await fetch('/api/v1/session', { credentials: 'same-origin' });
  if (res.status === 401) return null;
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as SessionInfo;
}

export function getHealth(): Promise<HealthInfo> {
  return fetchJson<HealthInfo>('/api/v1/health');
}

/** One ticket as returned by the tickets endpoints (Phase 5). */
export interface TicketInfo {
  id: number;
  guild_id: string;
  category_id: number;
  number: number;
  channel_id: string;
  creator_id: string;
  status: string;
  priority: string;
  assigned_to: string | null;
  subject: string;
  claimed_at: string | null;
  closed_at: string | null;
  rating: number | null;
  category_name?: string;
}

export interface TicketStats {
  open: number;
  claimed: number;
  closed: number;
  average_rating: number | null;
}

export interface TicketListResponse {
  tickets: TicketInfo[];
  stats: TicketStats;
}

export interface TicketNote {
  author_id: string;
  content: string;
  created_at: string;
}

export interface TicketEscalation {
  reason: string;
  escalated_by: string;
  escalated_to_team_id: number | null;
  created_at: string;
}

export interface TicketDetailResponse {
  ticket: TicketInfo;
  notes: TicketNote[];
  escalations: TicketEscalation[];
}

/** Lists tickets of one guild with statistics (newest first). */
export function getTickets(
  guildId: string,
  status?: 'open' | 'claimed' | 'closed',
): Promise<TicketListResponse> {
  const query = status ? `?status=${status}` : '';
  return fetchJson<TicketListResponse>(`/api/v1/servers/${guildId}/tickets${query}`);
}

/** Loads one ticket with notes and escalations. */
export function getTicketDetail(
  guildId: string,
  ticketId: number,
): Promise<TicketDetailResponse> {
  return fetchJson<TicketDetailResponse>(
    `/api/v1/servers/${guildId}/tickets/${ticketId}`,
  );
}

/** Starts the Discord OAuth2 login flow (backend redirects to Discord). */
export function startLogin(): void {
  window.location.href = '/auth/login';
}

/**
 * Claims a one-time login token from the URL fragment (`#login=<token>`).
 * The backend validates it and returns the session token as JSON (a
 * `Set-Cookie` header cannot be applied here: browsers drop cookies set on
 * fetch() responses from a page whose URL carries a fragment). The SPA then
 * stores the token itself — that is same-origin and always works. Returns
 * whether the claim succeeded; the fragment is removed from the URL.
 */
export async function claimLoginToken(): Promise<boolean> {
  const hash = window.location.hash;
  const prefix = '#login=';
  if (!hash.startsWith(prefix)) return false;

  const token = decodeURIComponent(hash.slice(prefix.length));
  console.log('[auth] login fragment found, claiming token…');
  window.history.replaceState(null, '', window.location.pathname);

  const res = await fetch('/api/v1/session/claim', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ token }),
  });
  console.log(`[auth] claim response: ${res.status}`);
  if (!res.ok) return false;

  // Store the returned session token as a first-party cookie ourselves.
  // 12 h lifetime, matching the server-side session expiry.
  const data = (await res.json().catch(() => null)) as { token?: string } | null;
  if (!data?.token) return false;
  document.cookie = `session=${encodeURIComponent(data.token)}; Max-Age=43200; Path=/; SameSite=Lax`;
  return true;
}
// ---------------------------------------------------------------------------
// Temp voice system (Phase 6 extension)
// ---------------------------------------------------------------------------

/** Extended temp voice settings of one guild. */
export interface TempVoiceSettings {
  enabled: boolean;
  template_name: string;
  user_limit: number;
  category_id: string | null;
  delete_delay_s: number;
  afk_timeout_s: number;
  cooldown_s: number;
  auto_transfer: boolean;
}

/** A join-to-create trigger channel. */
export interface TempVoiceTrigger {
  channel_id: string;
  preset_id: number | null;
  sort_order: number;
}

/** A channel preset (built-ins have `builtin: true` and are read-only). */
export interface TempVoicePreset {
  id: number;
  builtin: boolean;
  name: string;
  template_name: string;
  user_limit: number;
  visible: boolean;
  description: string | null;
}

export interface TempVoiceTriggersResponse {
  triggers: TempVoiceTrigger[];
  presets: TempVoicePreset[];
}

/** Audit log entry of the temp voice system. */
export interface TempVoiceLog {
  id: number;
  channel_id: string;
  action: string;
  actor_id: string;
  details: string | null;
  created_at: string;
}

/** Usage statistics of the temp voice system. */
export interface TempVoiceStats {
  active_channels: number;
  total_created: number;
  total_deleted: number;
  avg_lifetime_s: number | null;
  unique_owners: number;
  top_owners: { user_id: string; channels: number }[];
}

/** Loads guild settings (defaults when never configured). */
export function getTempVoiceSettings(guildId: string): Promise<{ settings: TempVoiceSettings }> {
  return fetchJson<{ settings: TempVoiceSettings }>(`/api/v1/servers/${guildId}/tempvoice`);
}

/** Saves guild settings; throws on validation errors (HTTP 400). */
export async function saveTempVoiceSettings(
  guildId: string,
  settings: TempVoiceSettings,
): Promise<void> {
  const res = await fetch(`/api/v1/servers/${guildId}/tempvoice`, {
    method: 'PUT',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(settings),
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
}

/** Loads triggers and presets in one round trip. */
export function getTempVoiceTriggers(
  guildId: string,
): Promise<TempVoiceTriggersResponse> {
  return fetchJson<TempVoiceTriggersResponse>(`/api/v1/servers/${guildId}/tempvoice/triggers`);
}

/** Adds a join-to-create trigger channel. */
export async function addTempVoiceTrigger(
  guildId: string,
  channelId: string,
  presetId: number | null,
): Promise<void> {
  const res = await fetch(`/api/v1/servers/${guildId}/tempvoice/triggers`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ channel_id: channelId, preset_id: presetId }),
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
}

/** Removes a join-to-create trigger channel. */
export async function removeTempVoiceTrigger(
  guildId: string,
  channelId: string,
): Promise<void> {
  const res = await fetch(`/api/v1/servers/${guildId}/tempvoice/triggers/${channelId}`, {
    method: 'DELETE',
    credentials: 'same-origin',
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
}

/** Creates a guild-specific channel preset. */
export async function createTempVoicePreset(
  guildId: string,
  preset: {
    name: string;
    template_name: string;
    user_limit: number;
    visible: boolean;
    description?: string | null;
  },
): Promise<number> {
  const res = await fetch(`/api/v1/servers/${guildId}/tempvoice/presets`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(preset),
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
  const data = (await res.json()) as { id: number };
  return data.id;
}

/** Deletes a guild-specific preset (built-ins cannot be deleted). */
export async function deleteTempVoicePreset(
  guildId: string,
  presetId: number,
): Promise<void> {
  const res = await fetch(`/api/v1/servers/${guildId}/tempvoice/presets/${presetId}`, {
    method: 'DELETE',
    credentials: 'same-origin',
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
}

/** Loads the guild audit log (newest first, max 100 entries). */
export function getTempVoiceLogs(guildId: string): Promise<{ logs: TempVoiceLog[] }> {
  return fetchJson<{ logs: TempVoiceLog[] }>(`/api/v1/servers/${guildId}/tempvoice/logs`);
}

/** Loads usage statistics. */
export function getTempVoiceStats(guildId: string): Promise<TempVoiceStats> {
  return fetchJson<TempVoiceStats>(`/api/v1/servers/${guildId}/tempvoice/stats`);
}

// ---------------------------------------------------------------------------
// System monitoring & backups (Phase 7)
// ---------------------------------------------------------------------------

/** Monitoring snapshot from `/api/v1/system/status`. */
export interface SystemStatus {
  version: string;
  uptime_s: number;
  bot_connected: boolean;
  database: string;
  server_count: number;
  error_events_24h: number;
  mem_total_bytes: number;
  mem_available_bytes: number;
  cpu_load_1m: number | null;
}

/** Structured system event (`/api/v1/system/events`). */
export interface SystemEvent {
  id: number;
  level: string;
  source: string;
  message: string;
  details: string | null;
  guild_id: string | null;
  created_at: string;
}

/** Backup record (`/api/v1/system/backups`). */
export interface BackupInfo {
  id: number;
  filename: string;
  size_bytes: number;
  checksum: string;
  kind: string;
}

export function getSystemStatus(): Promise<SystemStatus> {
  return fetchJson<SystemStatus>('/api/v1/system/status');
}

export function getSystemEvents(level?: string): Promise<{ events: SystemEvent[] }> {
  const query = level ? `?level=${level}` : '';
  return fetchJson<{ events: SystemEvent[] }>(`/api/v1/system/events${query}`);
}

export function getBackups(): Promise<{ backups: BackupInfo[] }> {
  return fetchJson<{ backups: BackupInfo[] }>('/api/v1/system/backups');
}

/** Triggers a manual backup (bot owner only). */
export async function createBackup(): Promise<BackupInfo> {
  const res = await fetch('/api/v1/system/backups', {
    method: 'POST',
    credentials: 'same-origin',
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
  return (await res.json()) as BackupInfo;
}

/** Deletes a backup (bot owner only). */
export async function deleteBackup(id: number): Promise<void> {
  const res = await fetch(`/api/v1/system/backups/${id}`, {
    method: 'DELETE',
    credentials: 'same-origin',
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `HTTP ${res.status}`);
  }
}

/** Restores a backup with integrity check (bot owner only, confirm=true). */
export async function restoreBackup(id: number): Promise<string> {
  const res = await fetch(`/api/v1/system/backups/${id}/restore`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ confirm: true }),
  });
  const body = (await res.json().catch(() => null)) as
    | { error?: string; warning?: string }
    | null;
  if (!res.ok) throw new Error(body?.error ?? `HTTP ${res.status}`);
  return body?.warning ?? '';
}

// --------------- API keys (Phase 8) ---------------

/** Scopes the backend accepts for new API keys (mirrors VALID_SCOPES). */
export const VALID_SCOPES = [
  'servers:read',
  'moderation:read',
  'tickets:read',
  'stats:read',
] as const;


export interface ApiKeyInfo {
  id: number;
  name: string;
  scopes: string[];
  guild_id: string | null;
  expires_at: string | null;
  revoked_at: string | null;
  last_used_at: string | null;
  created_at: string;
}

export interface ApiKeyListResponse {
  keys: ApiKeyInfo[];
  valid_scopes: string[];
}

export async function getApiKeys(): Promise<ApiKeyListResponse> {
  return fetchJson<ApiKeyListResponse>('/api/v1/apikeys');
}

/** Creates a key; the plaintext key is returned exactly once. */
export async function createApiKey(body: {
  name: string;
  scopes: string[];
  guild_id?: string;
  expires_in_days?: number;
}): Promise<{ key: string }> {
  const res = await fetch('/api/v1/apikeys', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const data = (await res.json()) as { key: string };
  return data;
}

export async function revokeApiKey(id: number): Promise<void> {
  const res = await fetch(`/api/v1/apikeys/${id}/revoke`, {
    method: 'POST',
    credentials: 'same-origin',
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
}

// --------------- Community (Phase 6 dashboard) ---------------

export interface CommunityOverview {
  xp: {
    enabled: boolean;
    min: number;
    max: number;
    cooldown_s: number;
    voice_enabled: boolean;
    members_with_xp: number;
    leaderboard: { user_id: string; xp: number; level: number }[];
  };
  giveaways: {
    id: number;
    channel_id: string;
    prize: string;
    winners_count: number;
    ends_at: string;
    status: string;
    entries: number;
  }[];
  polls: {
    id: number;
    question: string;
    options: string[];
    status: string;
    votes: number;
    ends_at: string | null;
  }[];
  roles: {
    rewards: { level: number; role_id: string }[];
    reaction: { id: number; emoji: string; role_id: string }[];
    autorole: string | null;
  };
}

export async function getCommunity(guildId: string): Promise<CommunityOverview> {
  return fetchJson<CommunityOverview>(`/api/v1/servers/${guildId}/community`);
}

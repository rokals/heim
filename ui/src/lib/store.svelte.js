import { tr, currentLang, hasStoredLang, setLang } from './i18n.js';
import { roomNames } from './house.js';
import { alreadyThere, explicit, mergeStates, repeatable } from './live.js';

// État partagé de l'interface : la liste des entités tenue à jour par le WebSocket,
// plus quelques utilitaires pour appeler l'API.

const KEY_TOKEN = 'heim_token';
const KEY_DEVICE = 'heim_device';
const KEY_DEVICE_NAME = 'heim_device_name';
const KEY_BOARD = 'heim_board';
const PENDING_MS = 15_000;
/** Heim accuse réception d'un ordre tout de suite : au-delà, la connexion est morte. */
const ACK_MS = 2500;

function storage(key, value) {
  try {
    if (value === undefined) return localStorage.getItem(key);
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // Navigation privée ou stockage bloqué : l'interface marche quand même, sans mémoire.
  }
  return null;
}

export const home = $state({
  entities: {},
  loaded: false,
  /** La box ne répond pas (Wi-Fi qui tarde, box qui redémarre). */
  unreachable: false,
  connected: false,
  needToken: false,
  /** Écran de connexion : la liste des prénoms */
  needLogin: false,
  loginUsers: [],
  /** Le compte connecté : { user, role, open } */
  me: null,
  /** Premier démarrage : { needed, netsetup, network } (null : pas besoin de l'assistant) */
  setup: null,
  /** La maison : { name, floors, rooms: [{ name, floor, icon }] } */
  layout: null,
  /** entity_id -> instant de la commande, tant que l'appareil n'a pas confirmé */
  pending: {},
  toasts: [],
  // Plugin → dernière fois que sa page a changé.
  plugins: {},
  integrations: {},
  targetId: null,
  now: Date.now(),
  /**
   * Les tableaux de bord que ce compte voit, et ses droits :
   * { boards: [{ id, name, icon, hidden, auto, sections }], home, locked, can_edit, can_add, can_manage }
   */
  boards: null,
  /** Le tableau affiché (identifiant). */
  board: storage(KEY_BOARD),
  /** Réglages de cet écran donnés par l'admin (Réglages > Écrans), ou null. */
  screen: null,
  /** Apparence : celle de la maison et celle du compte. */
  look: { house: {}, mine: null },
  /** « Identifier » demandé depuis un autre téléphone : le nom de l'écran s'affiche en grand. */
  identify: false,
  /** Change à chaque nouvelle d'un écran (la page Écrans se relit). */
  screensTick: 0,
  /** Lever et coucher du soleil (carte Soleil). */
  sun: null,
  automations: [],
  lastRun: {},
  /** Alarme : { status, config, log, snapshots } (null tant que pas chargé) */
  security: null,
  /** Centre de notifications : { notes, unread, seen_at } */
  center: null,
  /** Appairage Zigbee : { open, until, version, events } */
  pairing: { open: false, until: null, version: null, events: [] },
});

let token = new URLSearchParams(location.search).get('token') || storage(KEY_TOKEN) || '';

export function deviceId() {
  let id = storage(KEY_DEVICE);
  if (!id) {
    id = 'app_' + Math.random().toString(36).slice(2, 8);
    storage(KEY_DEVICE, id);
  }
  return id;
}

export function deviceLabel() {
  const saved = storage(KEY_DEVICE_NAME);
  if (saved) return saved;
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return 'iPhone';
  if (/iPad/.test(ua)) return 'iPad';
  if (/Android/.test(ua)) return /Mobile/.test(ua) ? tr("Téléphone Android") : tr("Tablette Android");
  if (/Windows/.test(ua)) return tr("Ordinateur Windows");
  if (/Mac/.test(ua)) return tr("Mac");
  return tr("Navigateur");
}

/** Ce que le navigateur dit être, pour la page Écrans (le nom, lui, peut être changé). */
export function deviceKind() {
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return 'iPhone';
  if (/iPad|Macintosh.*Mobile/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)) return 'iPad';
  if (/Android/.test(ua)) return /Mobile/.test(ua) ? tr("Téléphone Android") : tr("Tablette Android");
  if (/Windows/.test(ua)) return tr("Ordinateur Windows");
  if (/Mac/.test(ua)) return tr("Mac");
  return tr("Navigateur");
}

export function rememberDeviceLabel(name) {
  storage(KEY_DEVICE_NAME, name);
}

export function toast(text, kind = 'info') {
  const id = Math.random();
  home.toasts.push({ id, text, kind });
  setTimeout(() => {
    home.toasts = home.toasts.filter((t) => t.id !== id);
  }, 4500);
}

export async function api(path, { method = 'GET', body } = {}) {
  // Les messages du Pi (erreurs…) arrivent dans la langue de l'interface.
  const headers = { 'X-Heim-Lang': currentLang() };
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  if (token) headers.Authorization = 'Bearer ' + token;
  // Un Wi-Fi qui tarde ne doit pas laisser une requête pendre indéfiniment.
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 15_000);
  let res;
  try {
    res = await fetch('/api' + path, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: ctrl.signal,
    });
  } catch {
    const err = new Error(tr("Heim ne répond pas"));
    err.offline = true;
    throw err;
  } finally {
    clearTimeout(timer);
  }
  if (res.status === 401 && !path.startsWith('/auth/login')) {
    await needAuth();
    throw new Error(tr("Connexion requise"));
  }
  const data = res.status === 204 ? null : await res.json().catch(() => null);
  if (!res.ok) {
    const err = new Error(data?.error || tr("Erreur {status}", { status: res.status }));
    // Certaines réponses en disent plus (alarme : quels capteurs sont ouverts).
    err.status = res.status;
    err.data = data;
    throw err;
  }
  return data;
}

/** 401 : écran de connexion (comptes) ou code d'accès (HEIM_TOKEN sans compte). */
async function needAuth() {
  try {
    const st = await fetch('/api/auth/status').then((r) => r.json());
    // Premier passage sur cet appareil : la langue de la maison plutôt que celle du navigateur.
    if (!hasStoredLang() && st.lang) setLang(st.lang);
    if (st.open) home.needToken = true;
    else {
      home.loginUsers = st.users;
      home.needLogin = true;
    }
  } catch {
    home.needLogin = true;
  }
}

export async function loadMe() {
  try {
    home.me = await api('/auth/me');
    home.needLogin = false;
    home.unreachable = false;
    return true;
  } catch (e) {
    if (e.offline) home.unreachable = true;
    return false;
  }
}

export async function login(name, password) {
  await api('/auth/login', { method: 'POST', body: { name, password } });
  home.needLogin = false;
  await loadMe();
  connect();
}

export async function logout() {
  try {
    await api('/auth/logout', { method: 'POST' });
  } catch {
    /* déjà déconnecté */
  }
  home.me = null;
  if (ws) {
    ws.onclose = null;
    ws.close();
  }
  home.connected = false;
  await needAuth();
}

/** Droits du compte connecté (sans compte : tout est permis, comme avant). */
export function isAdmin() {
  return !home.me || home.me.role === 'admin';
}

export function isMember() {
  return !home.me || home.me.role === 'admin' || home.me.role === 'member';
}

export function setToken(value) {
  token = value.trim();
  storage(KEY_TOKEN, token || null);
  home.needToken = false;
  connect();
}

let ws;
let retry = 1000;
let retryTimer;
let attempt = 0;

// Le fil des nouvelles : entité → numéro du dernier changement reçu en direct.
let seq = 0;
let touched = {};
// Ordres envoyés, pas encore reçus par Heim : entité → { action, extra, timer }.
const unacked = {};
// Ordres partis dans le vide, à renvoyer dès la connexion revenue : entité → { action, extra, timer }.
const lost = {};

/** Premier démarrage : faut-il l'assistant ? (route publique) */
export async function loadSetup() {
  try {
    const st = await fetch('/api/setup', { headers: { 'X-Heim-Lang': currentLang() } }).then((r) => r.json());
    home.setup = st.needed ? st : null;
    return st;
  } catch {
    home.setup = null;
    return null;
  }
}

/**
 * `again` : on était connecté il y a un instant. On rouvre tout de suite, sans requête d'abord :
 * après une veille, le navigateur réutilise des connexions mortes et attend pour rien.
 */
export async function connect({ again = false } = {}) {
  clearTimeout(retryTimer);
  const mine = ++attempt;
  let ok = again && home.loaded;
  if (!ok) {
    if (home.setup === null && !home.loaded) await loadSetup();
    ok = await loadMe();
    // Une tentative plus récente est en route : elle seule compte.
    if (mine !== attempt) return;
  }
  if (!ok) {
    // Box injoignable (Wi-Fi qui tarde, box qui redémarre) : on réessaie, sans fin.
    // Refus d'accès : l'écran de connexion prend la main, pas de nouvel essai.
    if (home.unreachable && !home.needLogin && !home.needToken) {
      retryTimer = setTimeout(connect, retry);
      retry = Math.min(retry * 2, 10_000);
    }
    return;
  }
  drop();
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  const query = token ? '?token=' + encodeURIComponent(token) : '';
  ws = new WebSocket(`${proto}://${location.host}/api/ws${query}`);
  lastMessage = Date.now();
  ws.onopen = () => {
    retry = 1000;
    lastMessage = Date.now();
    home.connected = true;
    ws.send(JSON.stringify({ type: 'hello', target_id: deviceId(), name: deviceLabel(), kind: deviceKind(), lang: currentLang() }));
    for (const [id, o] of Object.entries(lost)) {
      clearTimeout(o.timer);
      delete lost[id];
      send(id, o.action, o.extra);
    }
    refreshIntegrations();
    loadBoards();
    loadScreen();
    loadLook();
    loadSun();
    if (isMember()) loadAutomations();
    loadSecurity();
    loadCenter();
    loadLayout();
    if (isMember()) loadPairing();
  };
  ws.onclose = () => {
    home.connected = false;
    // Un refus d'accès ressemble à une simple coupure : on vérifie avant de réessayer.
    api('/auth/me')
      .then(() => {
        retryTimer = setTimeout(connect, retry);
        retry = Math.min(retry * 2, 15_000);
      })
      .catch(() => {
        if (!home.needToken && !home.needLogin) {
          retryTimer = setTimeout(connect, retry);
          retry = Math.min(retry * 2, 15_000);
        }
      });
  };
  ws.onmessage = (msg) => {
    lastMessage = Date.now();
    handle(JSON.parse(msg.data));
  };
}

/** Lâche la connexion en cours. Ce qu'elle dirait encore ne compte plus. */
function drop() {
  if (!ws) return;
  ws.onopen = ws.onclose = ws.onmessage = null;
  ws.close();
  ws = null;
}

/** La connexion ne répond plus : on en ouvre une autre sans attendre. */
function reconnect() {
  drop();
  home.connected = false;
  retry = 1000;
  connect({ again: true });
}

// Un Pi débranché ne ferme pas proprement la connexion : sans nouvelles depuis 25 s malgré
// un ping toutes les 10 s, on la considère perdue.
let lastMessage = Date.now();
setInterval(() => {
  if (!ws || ws.readyState > WebSocket.OPEN) return;
  if (Date.now() - lastMessage > 25_000) {
    drop();
    home.connected = false;
    clearTimeout(retryTimer);
    retryTimer = setTimeout(connect, 1000);
    return;
  }
  if (ws.readyState !== WebSocket.OPEN) return;
  try {
    ws.send(JSON.stringify({ type: 'ping' }));
  } catch {
    /* fermée entre-temps */
  }
}, 10_000);

function clearPending(id) {
  if (id in home.pending) delete home.pending[id];
}

function handle(ev) {
  switch (ev.type) {
    case 'snapshot':
      seq++;
      for (const e of ev.entities) {
        touched[e.entity_id] = seq;
        // La réponse à un ordre est peut-être arrivée pendant la coupure.
        if (e.state?.last_updated !== home.entities[e.entity_id]?.state?.last_updated) clearPending(e.entity_id);
      }
      home.entities = Object.fromEntries(ev.entities.map((e) => [e.entity_id, e]));
      home.loaded = true;
      break;
    case 'entity_updated':
      touched[ev.entity.entity_id] = ++seq;
      home.entities[ev.entity.entity_id] = ev.entity;
      break;
    case 'entity_removed':
      touched[ev.entity_id] = ++seq;
      delete home.entities[ev.entity_id];
      break;
    case 'state_changed': {
      const e = home.entities[ev.entity_id];
      touched[ev.entity_id] = ++seq;
      if (e) e.state = ev.new;
      clearPending(ev.entity_id);
      if (ev.entity_id.startsWith('automation.') && isMember()) loadAutomationsSoon();
      break;
    }
    case 'ack':
      acked(ev.entity_id);
      // Rien ne changera : pas de « Extinction… » pendant 15 s pour une lampe déjà éteinte.
      if (alreadyThere(home.entities[ev.entity_id]?.state, ev.target)) clearPending(ev.entity_id);
      break;
    case 'command_timeout': {
      // Un groupe ou une scène : un seul message pour tous les appareils muets.
      silent.push(home.entities[ev.entity_id]?.name || ev.entity_id);
      clearTimeout(silentTimer);
      silentTimer = setTimeout(flushSilent, 800);
      clearPending(ev.entity_id);
      break;
    }
    case 'integration_status':
      home.integrations[ev.name] = { status: ev.status, detail: ev.detail };
      break;
    case 'notification': {
      const n = ev.notification;
      toast(n.title ? `${n.title} : ${n.message}` : n.message, n.level === 'info' ? 'info' : 'alert');
      break;
    }
    case 'welcome':
      home.targetId = ev.target_id;
      break;
    case 'push_expired':
      break;
    case 'screen_changed':
      home.screensTick++;
      if (ev.id === deviceId()) {
        if (ev.identify) {
          home.identify = true;
          setTimeout(() => (home.identify = false), 6000);
        } else loadScreen();
      }
      break;
    case 'settings_changed':
      if (ev.key === 'dashboards') loadBoards();
      if (ev.key === 'appearance') loadLook();
      if (ev.key === 'location') loadSun();
      if (ev.key === 'accounts') {
        loadMe();
        loadBoards();
        loadLook();
      }
      if (ev.key === 'security' || ev.key === 'security.log') loadSecuritySoon();
      if (ev.key === 'home') loadLayout();
      if (ev.key.startsWith('plugin.')) home.plugins[ev.key.slice(7)] = Date.now();
      break;
    case 'security':
      if (home.security) home.security.status = ev.status;
      loadSecuritySoon();
      break;
    case 'zigbee_bridge':
      home.pairing.open = ev.permit_join;
      home.pairing.until = ev.until;
      if (ev.version) home.pairing.version = ev.version;
      break;
    case 'zigbee_bridge_online':
      home.pairing.online = ev.online;
      if (!ev.online) home.pairing.open = false;
      break;
    case 'zigbee_device':
      home.pairing.events = [
        { at: new Date().toISOString(), event: ev.event, friendly_name: ev.friendly_name, detail: ev.detail },
        ...home.pairing.events,
      ].slice(0, 20);
      break;
    case 'center_changed':
      loadCenterSoon();
      break;
    case 'zigbee_map_changed':
      home.zigbeeMapTick = (home.zigbeeMapTick ?? 0) + 1;
      break;
    case 'automation_ran':
      home.lastRun[ev.id] = { ok: ev.ok, detail: ev.detail, at: Date.now() };
      loadAutomations();
      if (!ev.ok && ev.detail) toast(tr("Automatisme : {detail}", { detail: ev.detail }), 'alert');
      break;
    case 'error':
      if (ev.entity_id) {
        acked(ev.entity_id);
        clearPending(ev.entity_id);
      }
      toast(ev.error, 'alert');
      break;
  }
}

export async function refreshIntegrations() {
  try {
    home.integrations = await api('/integrations');
  } catch {
    /* pas grave : les événements suivants rempliront la liste */
  }
}

/** Envoie une commande (« turn_on », « turn_off », « toggle ») et marque l'entité en attente. */
export function command(entityId, action, extra = {}) {
  home.pending[entityId] = Date.now();
  setTimeout(() => {
    if (home.pending[entityId] && Date.now() - home.pending[entityId] >= PENDING_MS) clearPending(entityId);
  }, PENDING_MS);
  action = explicit(entityId, action, home.entities[entityId]?.state);
  acked(entityId);
  if (lost[entityId]) clearTimeout(lost[entityId].timer);
  delete lost[entityId];
  if (ws?.readyState === WebSocket.OPEN) send(entityId, action, extra);
  else post(entityId, action, extra);
}

function send(entityId, action, extra) {
  ws.send(JSON.stringify({ type: 'command', entity_id: entityId, action, ...extra }));
  unacked[entityId] = setTimeout(() => {
    // Parti dans le vide (téléphone qui sort de veille, Wi-Fi changé) : on reprend une vraie
    // connexion, et on renvoie l'ordre s'il est sans risque.
    delete unacked[entityId];
    const timer = setTimeout(() => {
      // Trop tard : un ordre ne part jamais longtemps après l'appui.
      delete lost[entityId];
      clearPending(entityId);
      toast(tr("Heim ne répond pas"), 'alert');
    }, 8000);
    if (repeatable(entityId, action)) lost[entityId] = { action, extra, timer };
    else {
      clearTimeout(timer);
      clearPending(entityId);
      toast(tr("Heim ne répond pas"), 'alert');
    }
    reconnect();
  }, ACK_MS);
}

function acked(entityId) {
  clearTimeout(unacked[entityId]);
  delete unacked[entityId];
}

function post(entityId, action, extra) {
  api(`/entities/${entityId}/command`, { method: 'POST', body: { action, ...extra } })
    .then((r) => {
      if (alreadyThere(home.entities[entityId]?.state, r?.target ?? r)) clearPending(entityId);
    })
    .catch((e) => {
      clearPending(entityId);
      toast(e.message, 'alert');
    });
}

/**
 * Modifie un appareil : pièce et masquage pour toutes ses entités, nom pour l'entité affichée.
 * Le nom est toujours renvoyé : une fois l'appareil modifié par l'utilisateur, c'est ce nom-là
 * qui s'affiche, et non plus celui de Zigbee2MQTT.
 */
export async function updateDevice(device, { name, room, hidden }, nameTarget = device.primary) {
  const shown = nameTarget.entity_id === device.primary.entity_id ? device.name : nameTarget.name;
  const finalName = (name ?? shown).trim() || shown;
  const jobs = device.entities.map((e) => {
    const patch = {};
    if (room !== undefined) patch.room = room || null;
    if (hidden !== undefined) patch.hidden = hidden;
    if (e.entity_id === nameTarget.entity_id) patch.name = finalName;
    return api(`/entities/${e.entity_id}`, { method: 'PATCH', body: patch });
  });
  await Promise.all(jobs);
}

/** Allume pour une durée, puis éteint tout seul (minuterie de carte). */
export async function turnOnFor(entityId, minutes) {
  home.pending[entityId] = Date.now();
  try {
    await api(`/entities/${entityId}/turn_on_for`, { method: 'POST', body: { minutes } });
  } catch (e) {
    clearPending(entityId);
    toast(e.message, 'alert');
  }
}

export async function loadBoards() {
  try {
    home.boards = await api('/dashboards');
  } catch {
    /* ancien Heim : rien */
  }
}

/** Le tableau qui s'affiche : imposé (compte, puis écran), sinon le dernier regardé. */
export function currentBoard() {
  const list = home.boards?.boards ?? [];
  if (!list.length) return null;
  const forced = home.boards.locked ? home.boards.home : home.screen?.lock_board ? home.screen.board : null;
  const pick = (id) => list.find((b) => b.id === id);
  return pick(forced) ?? pick(home.board) ?? pick(home.screen?.board) ?? pick(home.boards.home) ?? list[0];
}

/** Les tableaux entre lesquels on peut glisser (ni cachés, ni bloqués). */
export function navBoards() {
  const list = home.boards?.boards ?? [];
  if (home.boards?.locked || home.screen?.lock_board) return [];
  const cur = currentBoard();
  return list.filter((b) => !b.hidden || b.id === cur?.id);
}

export function showBoard(id) {
  home.board = id;
  storage(KEY_BOARD, id);
}

/** Ce compte, sur cet écran, peut-il modifier ou ajouter des cartes ? */
export function boardRights() {
  const b = home.boards;
  const s = home.screen;
  return {
    edit: Boolean(b?.can_edit) && (s?.can_edit ?? true),
    add: Boolean(b?.can_add) && (s?.can_add ?? true),
    manage: Boolean(b?.can_manage) && !s?.kiosk,
  };
}

/** Enregistre les sections d'un tableau (affichées tout de suite, puis confirmées). */
export async function saveBoard(id, sections) {
  const b = home.boards?.boards?.find((x) => x.id === id);
  const before = b ? $state.snapshot(b) : null;
  if (b) {
    b.sections = sections;
    b.auto = false;
  }
  try {
    await api(`/dashboards/${encodeURIComponent(id)}`, { method: 'PUT', body: { sections } });
  } catch (e) {
    if (b && before) Object.assign(b, before);
    toast(e.message, 'alert');
  }
}

/** L'admin enregistre toute la liste (nouveau tableau, renommé, caché, supprimé…). */
export async function saveBoards(boards) {
  try {
    const saved = await api('/dashboards', { method: 'PUT', body: { boards } });
    await loadBoards();
    return saved;
  } catch (e) {
    toast(e.message, 'alert');
    return null;
  }
}

export async function loadScreen() {
  try {
    home.screen = await api(`/screens/${encodeURIComponent(deviceId())}/config`);
  } catch {
    home.screen = null;
  }
}

export async function loadLook() {
  try {
    home.look = await api('/appearance');
  } catch {
    /* ancien Heim */
  }
}

export async function saveMyLook(look) {
  home.look.mine = look;
  try {
    await api('/appearance/me', { method: 'PUT', body: look });
  } catch (e) {
    toast(e.message, 'alert');
  }
}

export async function loadSun() {
  try {
    home.sun = await api('/sun');
  } catch {
    /* rien */
  }
}

/** Onglets cachés à ce compte ou sur cet écran. */
export function hiddenTabs() {
  return [...(home.me?.user?.access?.hidden_tabs ?? []), ...(home.screen?.hidden_tabs ?? [])];
}

export async function loadLayout() {
  try {
    home.layout = await api('/settings/home');
  } catch {
    /* pas de maison décrite */
  }
}

export async function saveLayout(layout) {
  home.layout = await api('/settings/home', { method: 'PUT', body: layout });
  return home.layout;
}

/** Les pièces dans l'ordre de la maison, puis celles trouvées sur les appareils. */
export function homeRooms() {
  const defined = (home.layout?.rooms ?? []).map((r) => r.name);
  const used = roomNames(Object.values(home.entities));
  return [...defined, ...used.filter((u) => !defined.includes(u))];
}

export async function loadSecurity() {
  try {
    home.security = await api('/security');
  } catch {
    /* alarme indisponible : la carte ne s'affiche pas */
  }
}

let securityTimer;
/** Plusieurs événements arrivent d'un coup (état + historique) : un seul rechargement. */
function loadSecuritySoon() {
  clearTimeout(securityTimer);
  securityTimer = setTimeout(loadSecurity, 150);
}

export async function loadPairing() {
  try {
    home.pairing = await api('/zigbee/pairing');
  } catch {
    /* pas de Zigbee */
  }
}

/** Adresse d'une photo de caméra (le jeton passe dans l'URL, une image ne sait pas l'envoyer). */
export function snapshotUrl(name) {
  const q = token ? '?token=' + encodeURIComponent(token) : '';
  return `/api/security/snapshots/${encodeURIComponent(name)}${q}`;
}

let automationsTimer;
function loadAutomationsSoon() {
  clearTimeout(automationsTimer);
  automationsTimer = setTimeout(loadAutomations, 200);
}

export async function loadAutomations() {
  try {
    home.automations = await api('/automations');
  } catch {
    /* rien */
  }
}

/**
 * Les infos techniques (signal, « vu il y a ») changent sans cesse : le noyau ne les pousse pas
 * en direct pour ne pas inonder le réseau. On les relit de temps en temps.
 */
export async function refreshEntities() {
  try {
    const since = seq;
    mergeStates(home.entities, await api('/entities'), touched, since);
  } catch {
    /* réessai au prochain tour */
  }
}

setInterval(() => {
  home.now = Date.now();
}, 500);

// Téléphone déverrouillé, appli revenue au premier plan, Wi-Fi retrouvé. La connexion d'avant la
// veille a souvent l'air ouverte alors qu'elle est morte : les boutons montreraient l'état d'avant.
if (typeof document !== 'undefined') {
  let probe;
  const now = () => {
    if (home.needLogin || home.needToken) return;
    if (!home.connected || ws?.readyState !== WebSocket.OPEN) return reconnect();
    const asked = Date.now();
    try {
      ws.send(JSON.stringify({ type: 'ping' }));
    } catch {
      return reconnect();
    }
    clearTimeout(probe);
    probe = setTimeout(() => {
      if (lastMessage < asked) reconnect();
    }, 1500);
    refreshEntities();
  };
  document.addEventListener('visibilitychange', () => document.visibilityState === 'visible' && now());
  // iPhone : l'appli rouverte telle quelle.
  addEventListener('pageshow', (e) => e.persisted && now());
  addEventListener('online', now);
}

setInterval(() => {
  if (home.connected) refreshEntities();
}, 60_000);

// ---- Centre de notifications ----------------------------------------------------------

let centerTimer;
function loadCenterSoon() {
  clearTimeout(centerTimer);
  centerTimer = setTimeout(loadCenter, 300);
}

export async function loadCenter() {
  try {
    home.center = await api('/center');
  } catch {
    /* pas de compte encore, ou ancienne box : pas de cloche */
  }
}

export async function centerSeen() {
  if (!home.center?.unread) return;
  home.center.unread = 0;
  await api('/center/seen', { method: 'POST' }).catch(() => {});
}

// ---- Appareils muets : un seul message --------------------------------------------------

let silent = [];
let silentTimer;
function flushSilent() {
  const names = [...new Set(silent)];
  silent = [];
  if (names.length === 1) {
    toast(tr("{name} ne répond pas. Vérifiez qu'il est alimenté.", { name: names[0] }), 'alert');
  } else if (names.length > 1) {
    const shown = names.slice(0, 4).join(', ') + (names.length > 4 ? '…' : '');
    toast(tr("{n} appareils ne répondent pas : {list}. Vérifiez qu'ils sont alimentés.", { n: names.length, list: shown }), 'alert');
  }
}

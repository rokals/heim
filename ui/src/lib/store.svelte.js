import { tr, currentLang, hasStoredLang, setLang } from './i18n.js';
import { roomNames } from './house.js';
import { alreadyThere, explicit, mergeStates, mayReload, patience, pause, repeatable } from './live.js';

// État partagé de l'interface : la liste des entités tenue à jour par le WebSocket,
// plus quelques utilitaires pour appeler l'API.

const KEY_TOKEN = 'heim_token';
const KEY_DEVICE = 'heim_device';
const KEY_DEVICE_NAME = 'heim_device_name';
const KEY_BOARD = 'heim_board';
const KEY_LAST = 'heim_last';
const KEY_DELAYS = 'heim_delays';
const KEY_RELOAD = 'heim_reload';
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
  /** Depuis quand on essaie de (re)joindre la box, ou null. */
  lostAt: Date.now(),
  /** Les dernières ouvertures et reprises : { at, how, ms, tries } (Réglages > Système). */
  delays: [],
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
  /** Météo : maintenant, heures, jours, alertes (null tant que pas chargée). */
  weather: null,
  /** Électricité, eau, fioul, gaz : { currency, lines, found } (totaux, par 5 minutes). */
  usage: null,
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

// Lectures de fond en route : abandonnées quand la connexion est refaite. Sur une connexion
// morte, elles bloqueraient les suivantes (le navigateur n'en garde que six par box).
const flying = new Set();

// Lectures demandées dans le même instant : elles partent ensemble, en un seul aller-retour.
let waiting = null;

/** Une lecture de fond, groupée avec ses voisines. */
function quick(path) {
  if (!waiting) {
    const all = (waiting = new Map());
    queueMicrotask(() => {
      waiting = null;
      readAll(all);
    });
  }
  const same = waiting.get(path);
  if (same) return same.promise;
  const one = Promise.withResolvers ? Promise.withResolvers() : deferred();
  waiting.set(path, one);
  return one.promise;
}

function deferred() {
  const d = {};
  d.promise = new Promise((resolve, reject) => Object.assign(d, { resolve, reject }));
  return d;
}

async function readAll(all) {
  const paths = [...all.keys()];
  if (paths.length === 1) return read(paths[0]).then(all.get(paths[0]).resolve, all.get(paths[0]).reject);
  let answers;
  try {
    answers = await read('/batch?' + paths.join('&'));
  } catch (e) {
    for (const one of all.values()) one.reject(e);
    return;
  }
  for (const [path, one] of all) {
    const { status = 0, body = null } = answers?.[path] ?? {};
    if (status >= 200 && status < 300) one.resolve(body);
    else one.reject(Object.assign(new Error(body?.error || tr("Erreur {status}", { status })), { status, data: body }));
  }
}

/** Vite, ou rien. Un second essai part sur une connexion neuve. */
async function read(path) {
  try {
    return await api(path, { ms: 4000, background: true });
  } catch (e) {
    if (!e.offline || !home.connected) throw e;
    return api(path, { ms: 8000, background: true });
  }
}

export async function api(path, { method = 'GET', body, ms = 15_000, background = false } = {}) {
  // Les messages du Pi (erreurs…) arrivent dans la langue de l'interface.
  const headers = { 'X-Heim-Lang': currentLang() };
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  if (token) headers.Authorization = 'Bearer ' + token;
  // Un Wi-Fi qui tarde ne doit pas laisser une requête pendre indéfiniment.
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), ms);
  if (background) flying.add(ctrl);
  let res;
  let data;
  try {
    res = await fetch('/api' + path, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: ctrl.signal,
    });
    // Le corps aussi peut rester en route.
    if (res.status !== 204 && res.status !== 401) {
      data = await res.json().catch((e) => {
        if (ctrl.signal.aborted) throw e;
        return null;
      });
    }
  } catch {
    const err = new Error(tr("Heim ne répond pas"));
    err.offline = true;
    throw err;
  } finally {
    clearTimeout(timer);
    flying.delete(ctrl);
  }
  if (res.status === 401 && path.startsWith('/auth/login')) data = await res.json().catch(() => null);
  if (res.status === 401 && !path.startsWith('/auth/login')) {
    await needAuth();
    throw new Error(tr("Connexion requise"));
  }
  if (!res.ok) {
    const err = new Error(data?.error || tr("Erreur {status}", { status: res.status }));
    // Certaines réponses en disent plus (alarme : quels capteurs sont ouverts).
    err.status = res.status;
    err.data = data;
    throw err;
  }
  return data ?? null;
}

/** 401 : écran de connexion (comptes) ou code d'accès (HEIM_TOKEN sans compte). */
async function needAuth() {
  forget();
  try {
    const st = await fetch('/api/auth/status', { signal: AbortSignal.timeout(5000) }).then((r) => r.json());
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

export async function loadMe(ms = 8000) {
  try {
    home.me = await api('/auth/me', { ms, background: true });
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
  attempt++;
  clearTimeout(retryTimer);
  drop();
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
let retryTimer;
// Essais depuis que la connexion est perdue.
let tries = 0;
let attempt = 0;

// Le fil des nouvelles : entité → numéro du dernier changement reçu en direct.
let seq = 0;
let touched = {};
// Ordres envoyés, pas encore reçus par Heim : entité → { action, extra, timer }.
const unacked = {};
// Ordres partis dans le vide, à renvoyer dès la connexion revenue : entité → { action, extra, timer }.
const lost = {};
// La mesure en cours : d'où l'on part et depuis quand.
let trip = { how: 'start', from: 0 };

/** Premier démarrage : faut-il l'assistant ? (route publique) */
export async function loadSetup() {
  try {
    const st = await fetch('/api/setup', { headers: { 'X-Heim-Lang': currentLang() }, signal: AbortSignal.timeout(patience(tries)) }).then((r) => r.json());
    home.setup = st.needed ? st : null;
    return st;
  } catch {
    home.setup = null;
    return null;
  }
}

/**
 * Rejoint la box. Une connexion bloquée ne dit rien : chaque essai a une durée, puis un autre
 * part. Sans fin, jusqu'à ce que la box réponde ou demande de se connecter.
 */
export async function connect() {
  clearTimeout(retryTimer);
  const mine = ++attempt;
  home.lostAt ??= Date.now();
  for (const c of flying) c.abort();
  drop();
  if (!home.loaded) {
    // Première ouverture sur cet appareil : qui est-on, et faut-il l'assistant ?
    const [, ok] = await Promise.all([home.setup === null ? loadSetup() : null, loadMe(patience(tries))]);
    // Une tentative plus récente est en route : elle seule compte.
    if (mine !== attempt) return;
    if (!ok) return again();
  }
  openSocket();
}

/** Nouvel essai, sauf si l'écran de connexion a pris la main. */
function again(wait = 300) {
  drop();
  home.connected = false;
  home.lostAt ??= Date.now();
  tries++;
  if (home.needLogin || home.needToken) return;
  clearTimeout(retryTimer);
  retryTimer = setTimeout(connect, wait);
  rescue();
}

/**
 * La box répond à une simple question, mais la connexion directe ne s'ouvre toujours pas : la page
 * elle-même est coincée. On la recharge, ce qui revient à fermer et rouvrir l'appli. Jamais si la
 * box est muette (l'écran resterait blanc), ni deux fois de suite.
 */
async function rescue() {
  if (tries < 3 || !home.lostAt || Date.now() - home.lostAt < 5000) return;
  if (document.visibilityState !== 'visible' || !mayReload(Date.now(), Number(storage(KEY_RELOAD)))) return;
  try {
    const res = await fetch('/api/auth/status', { cache: 'no-store', signal: AbortSignal.timeout(2000) });
    if (!res.ok || home.connected) return;
  } catch {
    return;
  }
  storage(KEY_RELOAD, String(Date.now()));
  location.reload();
}

/**
 * Ouvre la connexion directe. Un téléphone qui sort de pause laisse parfois une tentative sans
 * réponse, sans le dire : les premiers essais sont courts. (Inutile d'en lancer plusieurs de
 * front : un navigateur n'ouvre qu'une connexion directe à la fois vers la même box.)
 */
function openSocket() {
  const mine = attempt;
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  const query = token ? '?token=' + encodeURIComponent(token) : '';
  ws = new WebSocket(`${proto}://${location.host}/api/ws${query}`);
  lastMessage = Date.now();
  // Ouverte ne suffit pas : on attend les états, premier message de la box.
  let spoke = false;
  const deadline = setTimeout(() => !spoke && again(50), patience(tries));
  // Ça tarde : en attendant, les états sont lus par une requête ordinaire.
  setTimeout(() => {
    if (mine === attempt && !spoke && home.loaded) refreshEntities();
  }, 500);
  ws.onclose = () => {
    clearTimeout(deadline);
    // Un refus d'accès ressemble à une simple coupure : on vérifie, sans attendre la réponse.
    if (!spoke) loadMe(4000);
    again(pause(tries));
  };
  ws.onmessage = (msg) => {
    lastMessage = Date.now();
    handle(JSON.parse(msg.data));
    if (spoke) return;
    spoke = true;
    clearTimeout(deadline);
    arrived();
    greet();
  };
}

/** Se présente, envoie les ordres gardés, puis lit le reste de la maison. */
function greet() {
  ws.send(JSON.stringify({ type: 'hello', target_id: deviceId(), name: deviceLabel(), kind: deviceKind(), lang: currentLang() }));
  for (const [id, o] of Object.entries(lost)) {
    clearTimeout(o.timer);
    delete lost[id];
    send(id, o.action, o.extra);
  }
  loadMe();
  if (!home.setup) loadSetup();
  refreshIntegrations();
  loadBoards();
  loadScreen();
  loadLook();
  loadSun();
  loadWeather();
  loadUsage();
  if (isMember()) loadAutomations();
  loadSecurity();
  loadCenter();
  loadLayout();
  if (isMember()) loadPairing();
}

/** Les états sont là : tout est à jour. */
function arrived() {
  home.connected = true;
  home.unreachable = false;
  home.lostAt = null;
  if (trip) {
    const ms = Math.round(performance.now() - trip.from);
    home.delays = [{ at: Date.now(), how: trip.how, ms, tries: tries + 1 }, ...home.delays].slice(0, 20);
    storage(KEY_DELAYS, JSON.stringify(home.delays));
  }
  trip = null;
  tries = 0;
}

/** Lâche la connexion en cours. Ce qu'elle dirait encore ne compte plus. */
function drop() {
  if (!ws) return;
  ws.onopen = ws.onclose = ws.onmessage = ws.onerror = null;
  ws.close();
  ws = null;
}

/** La connexion ne répond plus, ou l'appli revient : on repart à neuf, tout de suite. */
function reconnect(how = 'lost') {
  trip ??= { how, from: performance.now() };
  home.connected = false;
  home.lostAt = Date.now();
  tries = 0;
  connect();
}

// Un Pi débranché ne ferme pas proprement la connexion : sans nouvelles depuis 25 s malgré
// un ping toutes les 10 s, on la considère perdue.
let lastMessage = Date.now();
setInterval(() => {
  if (!home.connected || ws?.readyState !== WebSocket.OPEN) return;
  if (Date.now() - lastMessage > 25_000) return reconnect();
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
      if (ev.page) newPage(ev.page);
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
      if (ev.key === 'usage' || ev.key === 'usage.totals') loadUsage();
      if (ev.key === 'weather' || ev.key === 'location') loadWeather();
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
    home.integrations = await quick('/integrations');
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
  if (ws?.readyState === WebSocket.OPEN) return send(entityId, action, extra);
  // Pendant la reconnexion : l'ordre part dès que la box est là.
  keep(entityId, action, extra);
  if (!home.lostAt) reconnect();
}

/** Garde un ordre quelques secondes, le temps de retrouver la box. */
function keep(entityId, action, extra) {
  const timer = setTimeout(() => {
    // Trop tard : un ordre ne part jamais longtemps après l'appui.
    delete lost[entityId];
    clearPending(entityId);
    toast(tr("Heim ne répond pas"), 'alert');
  }, 8000);
  lost[entityId] = { action, extra, timer };
}

function send(entityId, action, extra) {
  ws.send(JSON.stringify({ type: 'command', entity_id: entityId, action, ...extra }));
  unacked[entityId] = setTimeout(() => {
    // Parti dans le vide (téléphone qui sort de veille, Wi-Fi changé) : on reprend une vraie
    // connexion, et on renvoie l'ordre s'il est sans risque.
    delete unacked[entityId];
    if (repeatable(entityId, action)) keep(entityId, action, extra);
    else {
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
    home.boards = await quick('/dashboards');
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
    home.screen = await quick(`/screens/${encodeURIComponent(deviceId())}/config`);
  } catch (e) {
    if (!e.offline) home.screen = null;
  }
}

export async function loadLook() {
  try {
    home.look = await quick('/appearance');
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

export async function loadUsage() {
  try {
    home.usage = await quick('/usage');
  } catch {
    /* les derniers totaux restent affichés */
  }
}

export async function loadWeather() {
  try {
    home.weather = await quick('/weather');
  } catch {
    /* la dernière connue reste affichée */
  }
}

export async function loadSun() {
  try {
    home.sun = await quick('/sun');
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
    home.layout = await quick('/settings/home');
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
    home.security = await quick('/security');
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
    home.pairing = await quick('/zigbee/pairing');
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
    home.automations = await quick('/automations');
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
    mergeStates(home.entities, await quick('/entities'), touched, since);
  } catch {
    /* réessai au prochain tour */
  }
}

let tick = Date.now();
setInterval(() => {
  const gap = Date.now() - tick;
  tick = home.now = Date.now();
  // L'horloge a sauté : l'appli était en pause, même si le téléphone ne l'a pas dit.
  if (gap > 4000 && document.visibilityState === 'visible') back();
}, 500);

// Retour sur l'appli. Pendant qu'elle était en pause, le téléphone a coupé ses connexions sans le
// dire : elles ont l'air ouvertes, et tout ce qu'on y envoie se perd. On n'essaie même pas de
// savoir : une connexion neuve coûte moins d'une seconde.
let hiddenAt = null;
let backAt = 0;
function back() {
  if (home.needLogin || home.needToken || Date.now() - backAt < 1500) return;
  backAt = Date.now();
  reconnect('back');
}

if (typeof document !== 'undefined') {
  const show = () => {
    const away = hiddenAt === null ? 0 : Date.now() - hiddenAt;
    hiddenAt = null;
    if (away > 2000 || !home.connected) back();
  };
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') return show();
    hiddenAt = Date.now();
    remember();
  });
  // iPhone : l'appli rouverte telle quelle.
  addEventListener('pageshow', (e) => e.persisted && back());
  addEventListener('pagehide', remember);
  addEventListener('online', back);
}

// ---- La maison telle qu'on l'a vue en dernier -------------------------------------------
// Affichée dès l'ouverture, le temps de joindre la box. Reste sur cet appareil, effacée à la
// déconnexion.

const KEPT = ['me', 'boards', 'look', 'layout', 'screen', 'sun'];

function remember() {
  if (!home.loaded || !home.me || home.needLogin || home.needToken || home.setup?.needed) return;
  const kept = Object.fromEntries(KEPT.map((k) => [k, home[k]]));
  storage(KEY_LAST, JSON.stringify({ v: 1, at: Date.now(), entities: Object.values(home.entities), ...kept }));
}

function forget() {
  storage(KEY_LAST, null);
  home.loaded = false;
  home.entities = {};
}

try {
  home.delays = JSON.parse(storage(KEY_DELAYS)) ?? [];
  const last = JSON.parse(storage(KEY_LAST));
  if (last?.v === 1 && last.boards && Date.now() - last.at < 30 * 86_400_000) {
    for (const k of KEPT) if (last[k] !== undefined) home[k] = last[k];
    home.entities = Object.fromEntries(last.entities.map((e) => [e.entity_id, e]));
    home.loaded = true;
  }
} catch {
  /* mémoire illisible : on ouvre comme la première fois */
}

// ---- Page gardée par le téléphone ------------------------------------------------------

/** La box a une autre version de la page que celle gardée ici : on la prend, puis on recharge. */
async function newPage(id) {
  const mine = document.querySelector('meta[name="heim-page"]')?.content;
  if (!mine || mine === id || sessionStorage.getItem('heim_page') === id) return;
  try {
    const res = await fetch('/', { cache: 'reload', signal: AbortSignal.timeout(20_000) });
    const fresh = res.clone();
    if (!res.ok || !(await res.text()).includes(id)) return;
    if (globalThis.isSecureContext && 'caches' in globalThis) await (await caches.open('heim-shell-v1')).put('/', fresh);
    // Une seule fois par version : jamais de rechargement en boucle.
    sessionStorage.setItem('heim_page', id);
  } catch {
    return;
  }
  remember();
  location.reload();
}

// Les changements arrivent en direct. Cette relecture ne sert qu'aux « vu il y a… » et à la qualité
// du signal, qui bougent sans cesse et ne sont pas envoyés un par un : inutile écran éteint.
setInterval(() => {
  if (home.connected && document.visibilityState === 'visible') refreshEntities();
}, 300_000);

// L'iPhone peut fermer l'appli sans prévenir : on garde la maison au fur et à mesure.
setInterval(() => home.connected && remember(), 60_000);

// ---- Centre de notifications ----------------------------------------------------------

let centerTimer;
function loadCenterSoon() {
  clearTimeout(centerTimer);
  centerTimer = setTimeout(loadCenter, 300);
}

export async function loadCenter() {
  try {
    home.center = await quick('/center');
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

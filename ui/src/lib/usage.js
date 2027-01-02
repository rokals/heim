// Électricité, eau, fioul, gaz : mots, nombres et capteurs compatibles. Fonctions pures.

import { tr, locale } from './i18n.js';

/** Ce qu'on peut ajouter. topic : la page et la ligne de Sources où ça se range. */
export const KINDS = {
  grid: { topic: 'energy', name: tr("Compteur électrique"), hint: tr("Ce que la maison prend au réseau"), icon: 'bolt' },
  solar: { topic: 'energy', name: tr("Panneaux solaires"), hint: tr("Ce qu'ils produisent"), icon: 'sun' },
  battery: { topic: 'energy', name: tr("Batterie de la maison"), hint: tr("Ce qu'elle donne"), icon: 'battery' },
  device: { topic: 'energy', name: tr("Un appareil"), hint: tr("Une prise qui mesure : chauffe-eau, congélateur…"), icon: 'plug' },
  water: { topic: 'fluids', name: tr("Eau courante"), hint: tr("Le compteur de la maison, ou un débitmètre"), icon: 'drop' },
  rain: { topic: 'fluids', name: tr("Eau de récupération"), hint: tr("Une cuve, avec son niveau"), icon: 'drop' },
  fuel: { topic: 'fluids', name: tr("Fioul"), hint: tr("La cuve de la chaudière"), icon: 'flame' },
  gas: { topic: 'fluids', name: tr("Gaz de ville"), hint: tr("Le compteur de gaz"), icon: 'flame' },
  bottle: { topic: 'fluids', name: tr("Gaz en bouteille ou citerne"), hint: tr("Une balance, ou une jauge"), icon: 'flame' },
};
export const kindsOf = (topic) => Object.entries(KINDS).filter(([, k]) => k.topic === topic).map(([id, k]) => ({ id, ...k }));
export const topicOf = (kind) => KINDS[kind]?.topic;
export const isTank = (kind) => ['rain', 'fuel', 'bottle'].includes(kind);
export const linesOf = (u, topic) => (u?.lines ?? []).filter((l) => topicOf(l.kind) === topic);

export const ENERGY_KINDS = [
  { kind: 'energy_now', name: tr("Consommation du moment"), hint: tr("La puissance de toute la maison"), icon: 'bolt', w: 2, h: 2 },
  { kind: 'energy_today', name: tr("Électricité du jour"), hint: tr("Les kWh, le coût, et hier"), icon: 'bolt', w: 2, h: 2 },
  { kind: 'energy_month', name: tr("Électricité du mois"), hint: tr("Les kWh, le coût, et le mois dernier"), icon: 'bolt', w: 2, h: 2 },
  { kind: 'energy_solar', name: tr("Production solaire"), hint: tr("Maintenant et aujourd'hui"), icon: 'sun', w: 2, h: 2 },
  { kind: 'energy_chart', name: tr("Électricité heure par heure"), hint: tr("La journée en barres"), icon: 'grid', w: 4, h: 2 },
  { kind: 'energy_top', name: tr("Plus gros consommateurs"), hint: tr("Ce qui tire le plus en ce moment"), icon: 'plug', w: 4, h: 2 },
];

export const FLUID_KINDS = [
  { kind: 'usage_line', name: tr("Eau, fioul ou gaz"), hint: tr("Une cuve et son niveau, ou un compteur"), icon: 'drop', w: 2, h: 2 },
];

const num = (v, d) => new Intl.NumberFormat(locale(), { maximumFractionDigits: d }).format(v);

/** « 850 W », « 1,53 kVA », « 8,5 L/min ». */
export function power(v, unit = 'W') {
  if (v == null) return '–';
  if (unit === 'L/min') return `${num(v, 1)} L/min`;
  return Math.abs(v) >= 10_000 ? `${num(v / 1000, 1)} k${unit}` : `${num(Math.round(v), 0)} ${unit}`;
}

/** « 12,4 kWh » ; l'eau passe en m³ quand il y en a beaucoup. */
export function amount(v, unit) {
  if (v == null) return '–';
  if (unit === 'L' && v >= 10_000) return `${num(v / 1000, 1)} m³`;
  if (unit === 'L') return `${num(v, v < 10 ? 1 : 0)} L`;
  return `${num(v, v < 10 ? 2 : v < 100 ? 1 : 0)} ${unit}`;
}

export function money(v, currency = '€') {
  const s = new Intl.NumberFormat(locale(), { minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(v);
  return currency === '$' || currency === '£' ? `${currency}${s}` : `${s} ${currency}`;
}

const unitOf = (e) => String(e?.capabilities?.unit ?? '').trim().toLowerCase().replace('³', '3');
const WATTS = { w: 1, va: 1, kw: 1000, kva: 1000 };
const FLOWS = { 'l/min': 1, 'l/h': 1 / 60, 'm3/h': 1000 / 60, 'gal/min': 3.785, gpm: 3.785 };

/** La puissance (ou le débit) d'un capteur, en direct : { v, unit }, ou null. */
export function livePower(e) {
  const v = e?.state?.value;
  if (!e?.state || e.state.available === false || typeof v !== 'number' || v === -32768) return null;
  const u = unitOf(e);
  if (u in WATTS) return { v: v * WATTS[u], unit: u.endsWith('va') ? 'VA' : 'W' };
  return u in FLOWS ? { v: v * FLOWS[u], unit: 'L/min' } : null;
}

/** Additionne les lignes d'un type : { v, unit } en direct, ou null si aucune ne répond. */
export function liveSum(lines, entities) {
  const all = lines.map((l) => livePower(entities[l.power_entity])).filter(Boolean);
  if (!all.length) return null;
  return { v: all.reduce((a, x) => a + x.v, 0), unit: all.some((x) => x.unit === 'VA') ? 'VA' : all[0].unit };
}

/** La maison entière : réseau + solaire. */
export function houseNow(u, entities) {
  const all = u?.lines ?? [];
  const grid = liveSum(all.filter((l) => l.kind === 'grid'), entities);
  const solar = liveSum(all.filter((l) => l.kind === 'solar'), entities);
  return { grid, solar, home: grid && solar ? { v: Math.max(0, grid.v + solar.v), unit: grid.unit } : grid };
}

/** [quantité, coût] additionnés sur plusieurs lignes : 'today', 'month'… */
export const sum = (lines, k) => lines.reduce((a, l) => [a[0] + l[k][0], a[1] + l[k][1]], [0, 0]);

/** Deux lignes ou plus en une seule série. */
export function series(lines, k) {
  if (!lines.length) return [];
  return lines[0][k].map((x, i) => {
    const at = (l) => (k === 'hours' ? l[k][i] : l[k][i].v);
    const v = lines.reduce((a, l) => [a[0] + at(l)[0], a[1] + at(l)[1]], [0, 0]);
    return k === 'hours' ? { d: i, v } : { d: x.d, v };
  });
}

/** Ce qui tire le plus en ce moment : les capteurs de puissance, sauf compteur et production. */
export function topConsumers(u, entities, n = 5) {
  const not = new Set((u?.lines ?? []).filter((l) => l.kind !== 'device').map((l) => l.power_entity));
  // Un compteur reconnu mais pas encore ajouté n'est pas un consommateur non plus.
  const meter = (e) => /^zlinky/i.test(e.capabilities?.model ?? '');
  const names = new Map((u?.lines ?? []).filter((l) => l.kind === 'device').map((l) => [l.power_entity, l.name]));
  return Object.values(entities)
    .filter((e) => e.domain === 'sensor' && !e.hidden && !not.has(e.entity_id) && !meter(e) && unitOf(e) in WATTS)
    .map((e) => ({ id: e.entity_id, name: names.get(e.entity_id) ?? (e.user_edited ? e.name : e.capabilities?.device_name || e.name), room: e.room, now: livePower(e) }))
    .filter((x) => x.now && x.now.v >= 1)
    .sort((a, b) => b.now.v - a.now.v)
    .slice(0, n);
}

/** Les capteurs qui peuvent jouer un rôle pour ce type de ligne. */
export function candidates(role, kind, entities) {
  const electric = topicOf(kind) === 'energy';
  const units =
    role === 'power'
      ? Object.keys(electric ? WATTS : FLOWS)
      : role === 'index'
        ? electric ? ['kwh', 'wh', 'mwh'] : kind === 'bottle' ? [] : ['l', 'm3', 'gal', 'ft3']
        : kind === 'bottle' ? ['%', 'kg', 'g', 'l', 'cm', 'mm', 'm'] : ['%', 'l', 'm3', 'cm', 'mm', 'm', 'in'];
  const no = ['battery', 'humidity', 'soil_moisture', 'cpu', 'memory', 'disk', 'position', 'brightness'];
  return Object.values(entities)
    .filter((e) => e.domain === 'sensor' && !['usage', 'weather', 'system'].includes(e.integration))
    .filter((e) => units.includes(unitOf(e)) && !(role === 'level' && no.includes(e.capabilities?.kind)))
    .sort((a, b) => a.name.localeCompare(b.name));
}

/** Un capteur de niveau qui donne une hauteur demande la forme de la cuve. */
export const measuresHeight = (e) => ['cm', 'mm', 'm', 'in'].includes(unitOf(e));
export const measuresWeight = (e) => ['kg', 'g'].includes(unitOf(e));

export const priceUnit = (kind) => ({ water: 'm³', rain: 'm³', gas: 'm³', fuel: 'L', bottle: 'kg' })[kind] ?? 'kWh';

export function blankLine(kind) {
  const l = { id: '', kind, name: KINDS[kind].name, index: [] };
  if (isTank(kind)) Object.assign(l, { tank: { capacity: kind === 'bottle' ? 13 : 1000, height: 0, shape: 'upright', from_top: false, gap: 0, tare: 0 }, low_at: 15 });
  if (kind === 'device') l.name = '';
  if (kind === 'bottle') l.name = tr("Gaz");
  return l;
}

/** « 9 h », « 12 », « janv. » selon le graphique. */
export function barLabel(k, d) {
  if (k === 'hours') return locale().startsWith('fr') ? `${d} h` : `${String(d).padStart(2, '0')}:00`;
  const [y, m, day = 15] = d.split('-').map(Number);
  const at = new Date(y, m - 1, day, 12);
  return k === 'days' ? at.toLocaleDateString(locale(), { day: 'numeric', month: 'short' }) : at.toLocaleDateString(locale(), { month: 'short' });
}

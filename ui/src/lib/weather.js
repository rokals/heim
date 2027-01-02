// La météo, mise en mots : unités, noms du temps, phrases des alertes. Le serveur donne tout en
// °C, km/h, mm et secondes ; c'est ici qu'on passe aux unités choisies. Fonctions pures.

import { tr, locale } from './i18n.js';

/** Les blocs de la page, qui sont aussi des tuiles. */
export const WEATHER_KINDS = [
  { kind: 'weather_now', name: tr("Météo du moment"), hint: tr("Le temps qu’il fait, et les extrêmes du jour"), icon: 'cloud', w: 4, h: 2 },
  { kind: 'weather_hours', name: tr("Prochaines heures"), hint: tr("Température et pluie, heure par heure"), icon: 'timer', w: 4, h: 2 },
  { kind: 'weather_days', name: tr("Prochains jours"), hint: tr("Le temps de la semaine"), icon: 'grid', w: 4, h: 4 },
  { kind: 'weather_temperature', name: tr("Température dehors"), hint: tr("Maintenant, et les extrêmes du jour"), icon: 'thermo', w: 2, h: 2 },
  { kind: 'weather_wind', name: tr("Vent"), hint: tr("Force, rafales et direction"), icon: 'wind', w: 2, h: 2 },
  { kind: 'weather_rain', name: tr("Pluie"), hint: tr("Maintenant et dans les heures qui viennent"), icon: 'drop', w: 2, h: 2 },
  { kind: 'weather_sun', name: tr("Lever et coucher"), hint: tr("La course du soleil"), icon: 'sun', w: 2, h: 2 },
  { kind: 'weather_air', name: tr("Air dehors"), hint: tr("Humidité, pression, UV, luminosité"), icon: 'globe', w: 2, h: 2 },
  { kind: 'weather_alerts', name: tr("Alertes météo"), hint: tr("Celles de Heim et les officielles"), icon: 'alert', w: 4, h: 1 },
];

const CONDITIONS = {
  clear: [tr("Ensoleillé"), tr("Ciel dégagé")],
  partly_cloudy: [tr("Éclaircies"), tr("Peu nuageux")],
  cloudy: [tr("Couvert")],
  fog: [tr("Brouillard")],
  drizzle: [tr("Bruine")],
  rain: [tr("Pluie")],
  heavy_rain: [tr("Forte pluie")],
  freezing_rain: [tr("Pluie verglaçante")],
  snow: [tr("Neige")],
  hail: [tr("Grêle")],
  thunderstorm: [tr("Orage")],
};

export function conditionName(condition, day = true) {
  const c = CONDITIONS[condition];
  return c ? (day === false && c[1]) || c[0] : '';
}

const nf = (d) => new Intl.NumberFormat(locale(), { maximumFractionDigits: d });

export function tempValue(c, units) {
  return units?.temp === 'f' ? c * 1.8 + 32 : c;
}

/** « 8° » ; l'unité se lit dans les réglages, inutile de la répéter partout. */
export function temp(c, units) {
  if (c == null) return '–';
  const v = Math.round(tempValue(c, units));
  return `${v === 0 ? 0 : v}°`;
}

export const WIND_UNITS = { kmh: 'km/h', mph: 'mph', ms: 'm/s', kn: tr("nœuds") };
const WIND_FACTOR = { kmh: 1, mph: 1 / 1.609344, ms: 1 / 3.6, kn: 1 / 1.852 };

export function windValue(kmh, units) {
  return kmh * (WIND_FACTOR[units?.wind] ?? 1);
}

export const windUnit = (units) => WIND_UNITS[units?.wind] ?? 'km/h';

export function wind(kmh, units) {
  return kmh == null ? '–' : `${Math.round(windValue(kmh, units))} ${windUnit(units)}`;
}

export function rain(mm) {
  if (mm == null) return '–';
  return `${nf(mm < 10 ? 1 : 0).format(mm)} mm`;
}

const DIRECTIONS = [tr("N"), tr("NE"), tr("E"), tr("SE"), tr("S"), tr("SO"), tr("O"), tr("NO")];

/** D'où vient le vent, en lettres. */
export function direction(deg) {
  return deg == null ? '' : DIRECTIONS[Math.round(deg / 45) % 8];
}

export function uvName(uv) {
  if (uv < 3) return tr("peu élevé");
  if (uv < 6) return tr("modéré");
  if (uv < 8) return tr("élevé");
  return uv < 11 ? tr("très élevé") : tr("extrême");
}

export function clockTime(s) {
  return new Date(s * 1000).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
}

/** « 14 h » en français, « 14:00 » ailleurs. */
export function hourLabel(s) {
  const d = new Date(s * 1000);
  return locale().startsWith('fr') ? `${d.getHours()} h` : clockTime(s);
}

const dayKey = (d) => `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;

/** « 18 h », ou « demain 3 h ». */
export function momentLabel(s, now = Date.now()) {
  const d = new Date(s * 1000);
  const n = new Date(now);
  if (dayKey(d) === dayKey(n)) return hourLabel(s);
  n.setDate(n.getDate() + 1);
  if (dayKey(d) === dayKey(n)) return tr("demain {h}", { h: hourLabel(s) });
  return `${d.toLocaleDateString(locale(), { weekday: 'short' })} ${hourLabel(s)}`;
}

/** « Aujourd'hui », « Demain », « mar. 5 ». */
export function dayLabel(date, now = Date.now()) {
  const [y, m, d] = date.split('-').map(Number);
  const at = new Date(y, m - 1, d, 12);
  const n = new Date(now);
  if (dayKey(at) === dayKey(n)) return tr("Aujourd'hui");
  n.setDate(n.getDate() + 1);
  if (dayKey(at) === dayKey(n)) return tr("Demain");
  const s = at.toLocaleDateString(locale(), { weekday: 'short', day: 'numeric' });
  return s.charAt(0).toUpperCase() + s.slice(1);
}

export const HEIM_ALERTS = {
  gust: { title: tr("Fortes rafales"), icon: 'wind', tone: 'orange' },
  frost: { title: tr("Gel"), icon: 'thermo', tone: 'blue' },
  rain: { title: tr("Fortes pluies"), icon: 'drop', tone: 'blue' },
  heat: { title: tr("Forte chaleur"), icon: 'sun', tone: 'orange' },
  storm: { title: tr("Orages"), icon: 'bolt', tone: 'orange' },
  snow: { title: tr("Neige ou verglas"), icon: 'snow', tone: 'blue' },
};

function span(from, to, now) {
  if (from == null || to == null) return '';
  // Commencé, ou dans l'heure : seule la fin compte.
  if (from * 1000 <= now + 60_000) return tr("jusqu'à {to}", { to: momentLabel(to, now) });
  return tr("de {from} à {to}", { from: momentLabel(from, now), to: momentLabel(to, now) });
}

const upper = (s) => s.charAt(0).toUpperCase() + s.slice(1);

/** Une alerte de Heim, prête à afficher : { id, title, text, icon, tone }. */
export function heimAlert(a, units, now = Date.now()) {
  const info = HEIM_ALERTS[a.kind] ?? { title: a.kind, icon: 'alert', tone: 'orange' };
  // Gel prévu dans la nuit : on le dit comme on le dirait.
  const h = new Date(a.from * 1000).getHours();
  const title = a.kind === 'frost' && !a.measured && (h >= 19 || h < 8) ? tr("Gel cette nuit") : info.title;
  let peak = '';
  if (a.peak != null) {
    peak = a.kind === 'gust' ? wind(a.peak, units) : a.kind === 'rain' ? tr("{v} en une heure", { v: rain(a.peak) }) : temp(a.peak, units);
  }
  const text = a.measured
    ? tr("{v} mesurés en ce moment", { v: peak })
    : [peak && tr("jusqu'à {v}", { v: peak }), span(a.from, a.to, now)].filter(Boolean).join(', ');
  return { ...info, id: `heim:${a.kind}`, title, text: upper(text) };
}

export const SEVERITIES = { yellow: tr("jaune"), orange: tr("orange"), red: tr("rouge") };
const HAZARD_ICONS = { wind: 'wind', rain: 'drop', thunderstorm: 'bolt', flood: 'drop', snow: 'snow', heat: 'sun', cold: 'thermo', avalanche: 'snow', coastal: 'drop', fog: 'cloud', fire: 'flame' };
const SAME = { gust: 'wind', rain: 'rain', storm: 'thunderstorm', snow: 'snow', heat: 'heat', frost: 'cold' };
const RANK = { yellow: 0, orange: 1, red: 2 };

export function officialAlert(a, now = Date.now()) {
  return {
    id: `official:${a.hazard}:${a.severity}`,
    title: a.title,
    text: upper(span(a.from, a.to, now)),
    more: a.text,
    icon: HAZARD_ICONS[a.hazard] ?? 'alert',
    tone: a.severity,
  };
}

/** Ce qui mérite le bandeau de l'accueil : les alertes de Heim, et les officielles assez graves. */
export function bannerAlerts(w, now = Date.now()) {
  if (!w?.banner) return [];
  const official = (w.official?.items ?? [])
    .filter((a) => RANK[a.severity] >= RANK[w.official_from ?? 'orange'])
    .map((a) => ({ ...officialAlert(a, now), source: w.official.source?.name }));
  // Le service officiel le dit déjà : inutile de le dire deux fois.
  const said = new Set((w.official?.items ?? []).filter((a) => RANK[a.severity] >= RANK[w.official_from ?? 'orange']).map((a) => a.hazard));
  return [...official, ...(w.alerts ?? []).filter((a) => !said.has(SAME[a.kind])).map((a) => heimAlert(a, w.units, now))];
}

/** Les capteurs de Heim qui peuvent donner une mesure de la station. */
const UNITS = {
  temperature: ['°c', '°f'],
  humidity: ['%'],
  pressure: ['hpa', 'mbar', 'kpa', 'pa', 'inhg', 'mmhg'],
  wind: ['km/h', 'm/s', 'mph', 'kn', 'kt'],
  gust: ['km/h', 'm/s', 'mph', 'kn', 'kt'],
  wind_dir: ['°', 'deg'],
  rain: ['mm/h', 'in/h'],
  light: ['lx', 'lux'],
};
const KINDS = {
  humidity: ['humidity'],
  uv: ['uv', 'uv_index'],
  light: ['illuminance', 'illuminance_lux'],
};

export const MEASURES = [
  { id: 'temperature', name: tr("Température") },
  { id: 'humidity', name: tr("Humidité") },
  { id: 'pressure', name: tr("Pression") },
  { id: 'wind', name: tr("Vent moyen") },
  { id: 'gust', name: tr("Rafales") },
  { id: 'wind_dir', name: tr("Direction du vent") },
  { id: 'rain', name: tr("Intensité de la pluie") },
  { id: 'uv', name: tr("Indice UV") },
  { id: 'light', name: tr("Luminosité") },
];

export function stationCandidates(measure, entities) {
  return entities
    .filter((e) => e.domain === 'sensor' && !['weather', 'system'].includes(e.integration))
    .filter((e) => {
      const unit = String(e.capabilities?.unit ?? '').toLowerCase();
      const kind = e.capabilities?.kind ?? '';
      // Un pourcentage peut être une pile : l'humidité se reconnaît à son nom.
      if (KINDS[measure]) return KINDS[measure].includes(kind) || (measure === 'light' && UNITS.light.includes(unit));
      if (measure === 'temperature' && kind === 'device_temperature') return false;
      return UNITS[measure]?.includes(unit);
    })
    .sort((a, b) => a.name.localeCompare(b.name));
}

/** Seuil affiché ↔ seuil gardé (toujours en °C, km/h, mm). */
export function thresholdShown(kind, v, units) {
  if (kind === 'gust') return Math.round(windValue(v, units));
  return kind === 'rain' ? v : Math.round(tempValue(v, units) * 10) / 10;
}

export function thresholdStored(kind, v, units) {
  if (kind === 'gust') return v / (WIND_FACTOR[units?.wind] ?? 1);
  return kind !== 'rain' && units?.temp === 'f' ? (v - 32) / 1.8 : v;
}

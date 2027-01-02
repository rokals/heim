import { test } from 'node:test';
import assert from 'node:assert/strict';
import { bannerAlerts, dayLabel, direction, heimAlert, momentLabel, rain, stationCandidates, temp, thresholdShown, thresholdStored, wind } from './weather.js';

const at = (h, d = 2) => new Date(2027, 0, d, h).getTime();
const s = (h, d) => at(h, d) / 1000;

test('unités', () => {
  assert.equal(temp(-0.3, {}), '0°');
  assert.equal(temp(10, { temp: 'f' }), '50°');
  assert.equal(wind(36, { wind: 'ms' }), '10 m/s');
  assert.equal(wind(null, {}), '–');
  assert.equal(rain(1.26), '1,3 mm');
  assert.equal(direction(350), 'N');
  assert.equal(direction(240), 'SO');
  const u = { temp: 'f', wind: 'mph' };
  assert.equal(thresholdShown('gust', 80, u), 50);
  assert.ok(Math.abs(thresholdStored('gust', 50, u) - 80.47) < 0.01);
  assert.equal(thresholdStored('frost', thresholdShown('frost', 0, u), u), 0);
});

test('heures et jours', () => {
  assert.equal(momentLabel(s(18), at(10)), '18 h');
  assert.equal(momentLabel(s(3, 3), at(22)), 'demain 3 h');
  assert.equal(dayLabel('2027-01-02', at(10)), "Aujourd'hui");
  assert.equal(dayLabel('2027-01-03', at(23)), 'Demain');
});

test('les phrases des alertes', () => {
  const g = heimAlert({ kind: 'gust', from: s(18), to: s(23), peak: 95 }, {}, at(10));
  assert.equal(g.title, 'Fortes rafales');
  assert.equal(g.text, "Jusqu'à 95 km/h, de 18 h à 23 h");
  const f = heimAlert({ kind: 'frost', from: s(3, 3), to: s(8, 3), peak: -2.4 }, {}, at(20));
  assert.equal(f.title, 'Gel cette nuit');
  assert.equal(heimAlert({ kind: 'gust', from: s(10), to: s(11), peak: 90, measured: true }, {}, at(10)).text, '90 km/h mesurés en ce moment');
});

test('le bandeau : officielles assez graves, puis Heim', () => {
  const w = {
    banner: true,
    official_from: 'orange',
    units: {},
    alerts: [{ kind: 'snow', from: s(10), to: s(12) }],
    official: { source: { name: 'X' }, items: [{ hazard: 'wind', severity: 'red', title: 'Vent' }, { hazard: 'rain', severity: 'yellow', title: 'Pluie' }] },
  };
  assert.deepEqual(bannerAlerts(w, at(10)).map((a) => a.title), ['Vent', 'Neige ou verglas']);
  assert.deepEqual(bannerAlerts({ ...w, banner: false }), []);
  assert.deepEqual(bannerAlerts(null), []);
});

test('les capteurs proposés pour la station', () => {
  const e = (id, unit, kind, extra = {}) => ({ entity_id: id, domain: 'sensor', name: id, capabilities: { unit, kind }, ...extra });
  const all = [e('t', '°C', 'temperature'), e('cpu', '°C', 'temperature', { integration: 'system' }), e('pile', '%', 'battery'), e('hum', '%', 'humidity'), e('v', 'm/s', 'wind_speed')];
  const ids = (m) => stationCandidates(m, all).map((x) => x.entity_id);
  assert.deepEqual(ids('temperature'), ['t']);
  assert.deepEqual(ids('humidity'), ['hum']);
  assert.deepEqual(ids('gust'), ['v']);
});

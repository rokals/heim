import { test } from 'node:test';
import assert from 'node:assert/strict';
import { amount, candidates, houseNow, money, power, series, sum, topConsumers } from './usage.js';

const s = (id, v, unit, extra = {}) => ({ entity_id: id, domain: 'sensor', name: id, capabilities: { unit, ...extra.capabilities }, state: { value: v, available: true }, ...Object.fromEntries(Object.entries(extra).filter(([k]) => k !== 'capabilities')) });
const plain = (x) => x.replace(/[\u202f\u00a0]/g, ' ');

test('nombres', () => {
  assert.equal(plain(power(1530, 'VA')), '1 530 VA');
  assert.equal(plain(power(12_400)), '12,4 kW');
  assert.equal(amount(3.456, 'kWh'), '3,46 kWh');
  assert.equal(amount(12_500, 'L'), '12,5 m³');
  assert.equal(money(1.5), '1,50 €');
  assert.equal(money(1.5, '$'), '$1,50');
});

test('la maison : réseau et solaire', () => {
  const ents = { g: s('g', 1.5, 'kVA'), p: s('p', 400, 'W') };
  const u = { lines: [{ kind: 'grid', power_entity: 'g' }, { kind: 'solar', power_entity: 'p' }] };
  assert.deepEqual(houseNow(u, ents).home, { v: 1900, unit: 'VA' });
  ents.g.state.value = -32768;
  assert.equal(houseNow(u, ents).home, null);
});

test('plus gros consommateurs : ni le compteur, ni la production', () => {
  const ents = { g: s('g', 3000, 'W'), a: s('a', 50, 'W'), b: s('b', 2000, 'W'), c: s('c', 0, 'W'), z: s('z', 900, 'VA', { capabilities: { unit: 'VA', model: 'ZLinky_TIC' } }) };
  const u = { lines: [{ kind: 'grid', power_entity: 'g' }, { kind: 'device', power_entity: 'b', name: 'Chauffe-eau' }] };
  assert.deepEqual(topConsumers(u, ents).map((x) => x.name), ['Chauffe-eau', 'a']);
});

test('séries et sommes', () => {
  const l = (a) => ({ today: [a, 1], days: [{ d: '2027-01-01', v: [a, 2] }], hours: [[a, 0]] });
  assert.deepEqual(sum([l(1), l(2)], 'today'), [3, 2]);
  assert.deepEqual(series([l(1), l(2)], 'days'), [{ d: '2027-01-01', v: [3, 4] }]);
  assert.deepEqual(series([l(1), l(2)], 'hours'), [{ d: 0, v: [3, 0] }]);
});

test('seuls les capteurs compatibles', () => {
  const ents = { a: s('a', 1, 'kWh'), b: s('b', 1, 'm³'), c: s('c', 1, '%', { capabilities: { unit: '%', kind: 'battery' } }), d: s('d', 1, 'cm') };
  const ids = (...x) => candidates(...x, ents).map((e) => e.entity_id);
  assert.deepEqual(ids('index', 'grid'), ['a']);
  assert.deepEqual(ids('index', 'water'), ['b']);
  assert.deepEqual(ids('level', 'rain'), ['b', 'd']);
});

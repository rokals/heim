import test from 'node:test';
import assert from 'node:assert/strict';
import { alreadyThere, explicit, mayReload, mergeStates, patience, pause, repeatable } from './live.js';

test('basculer : l’inverse de ce qui est affiché', () => {
  assert.equal(explicit('light.a', 'toggle', { value: 'on' }), 'turn_off');
  assert.equal(explicit('switch.a', 'toggle', { value: 'off' }), 'turn_on');
  assert.equal(explicit('switch.a', 'toggle', { value: null }), 'toggle');
  assert.equal(explicit('scene.soir', 'toggle', { value: 'on' }), 'toggle');
  assert.equal(explicit('light.a', 'turn_on', { value: 'on' }), 'turn_on');
});

test('seuls les ordres précis se renvoient', () => {
  assert.ok(repeatable('light.a', 'turn_off'));
  assert.ok(!repeatable('light.a', 'toggle'));
  assert.ok(!repeatable('scene.soir', 'turn_on'));
});

test('déjà dans l’état demandé', () => {
  assert.ok(alreadyThere({ value: 'off' }, { on: false }));
  assert.ok(!alreadyThere({ value: 'on' }, { on: false }));
  assert.ok(!alreadyThere({ value: 'on' }, { on: true, brightness: 20 }));
  assert.ok(!alreadyThere(undefined, { on: false }));
});

test('une réponse en retard n’écrase pas un changement plus récent', () => {
  const entities = {
    'light.a': { entity_id: 'light.a', state: { value: 'off' } },
    'light.b': { entity_id: 'light.b', state: { value: 'off', last_seen: 1 } },
  };
  const late = [
    { entity_id: 'light.a', state: { value: 'on' } },
    { entity_id: 'light.b', state: { value: 'off', last_seen: 2 } },
    { entity_id: 'light.c', state: { value: 'on' } },
  ];
  mergeStates(entities, late, { 'light.a': 5, 'light.b': 3 }, 4);
  assert.equal(entities['light.a'].state.value, 'off');
  assert.equal(entities['light.b'].state.last_seen, 2);
  assert.equal(entities['light.c'].state.value, 'on');
});

test('les essais sont courts puis plus patients, sans jamais s’arrêter', () => {
  assert.equal(patience(0), 1000);
  assert.ok(patience(3) > patience(1));
  assert.equal(patience(50), 9000);
  assert.equal(pause(0), 300);
  assert.equal(pause(50), 8000);
});

test('jamais deux rechargements de suite', () => {
  assert.ok(mayReload(1_000_000, 0));
  assert.ok(mayReload(1_000_000, NaN));
  assert.ok(!mayReload(1_000_000, 950_000));
  assert.ok(mayReload(1_000_000, 700_000));
});

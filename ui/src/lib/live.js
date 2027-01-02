// Ce qui garde les boutons justes : l'ordre des nouvelles, et les ordres sans accusé de réception.

/** Domaines dont « basculer » veut dire l'inverse de ce qui est affiché. */
const TWO_STATES = ['light', 'switch', 'group', 'siren'];

/**
 * « Basculer » devient l'ordre précis que la personne voit : bouton allumé, on éteint. Même si
 * l'état a changé entre-temps, ou si l'ordre part deux fois, le résultat est celui voulu.
 */
export function explicit(entityId, action, state) {
  if (action !== 'toggle' || !TWO_STATES.includes(entityId.split('.')[0])) return action;
  if (state?.value === 'on') return 'turn_off';
  if (state?.value === 'off') return 'turn_on';
  return action;
}

/** Un ordre qu'on peut renvoyer sans risque : le recevoir deux fois ne change rien. */
export function repeatable(entityId, action) {
  return TWO_STATES.includes(entityId.split('.')[0]) && action !== 'toggle';
}

/** L'appareil est déjà comme demandé : il n'enverra rien de plus. */
export function alreadyThere(state, target) {
  if (!state || !target) return false;
  if (target.brightness != null || target.color_temp != null) return false;
  return state.value === (target.on ? 'on' : 'off');
}

/**
 * Relire la liste prend du temps : ce qui a changé en direct pendant ce temps est plus récent
 * que la réponse. `touched` : entité → numéro du dernier changement reçu.
 */
export function mergeStates(entities, list, touched, since) {
  for (const e of list) {
    if ((touched[e.entity_id] ?? 0) > since) continue;
    const current = entities[e.entity_id];
    if (!current) entities[e.entity_id] = e;
    else if (e.state) current.state = { ...current.state, ...e.state };
  }
}

/** Durée laissée à chaque essai (ms) : courte d'abord, plus longue si la liaison est lente. */
export function patience(tries) {
  return [1000, 1000, 1500, 2500, 5000][tries] ?? 9000;
}

/** Attente avant l'essai suivant quand la box refuse (elle redémarre, sans doute). */
export function pause(tries) {
  return Math.min(300 * 2 ** tries, 8000);
}

/** Recharger la page est un dernier recours : au plus une fois toutes les trois minutes. */
export function mayReload(now, last) {
  return !(last > 0) || now - last > 180_000 || now < last;
}

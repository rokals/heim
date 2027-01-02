<script>
  // Une ligne d'électricité, d'eau, de fioul ou de gaz : son nom, ses capteurs, ses prix. Seuls
  // les capteurs compatibles sont proposés, et seules les questions utiles sont posées.
  import { untrack } from 'svelte';
  import { tr } from '../../lib/i18n.js';
  import { home } from '../../lib/store.svelte.js';
  import { KINDS, candidates, isTank, measuresHeight, measuresWeight, priceUnit, topicOf } from '../../lib/usage.js';
  import Icon from '../Icon.svelte';
  import Sheet from '../Sheet.svelte';

  let { line, currency, onsave, ondelete = null, onclose } = $props();

  let l = $state(untrack(() => ({ index: [], off_hours: [], ...$state.snapshot(line) })));
  let sure = $state(false);
  let busy = $state(false);

  const kind = untrack(() => line.kind);
  const electric = topicOf(kind) === 'energy';
  const tank = isTank(kind);
  const options = $derived({
    power: candidates('power', kind, home.entities),
    index: candidates('index', kind, home.entities),
    level: candidates('level', kind, home.entities),
  });
  const LABELS = {
    power: electric ? tr("Puissance en direct (W ou VA)") : tr("Débit en direct (L/min)"),
    index: electric ? tr("Index (kWh)") : tr("Index ou volume total"),
  };
  const levelSensor = $derived(home.entities[l.level]);
  const height = $derived(measuresHeight(levelSensor));
  const weight = $derived(measuresWeight(levelSensor));
  const full = $derived(tank && kind !== 'bottle' ? tr("Contenance (litres)") : tr("Contenance (kg de gaz)"));
  const ok = $derived(l.name.trim() && (l.power || l.level || l.index.some((i) => i.entity)));
  const where = (e) => `${e.name}${e.room ? ` (${e.room})` : ''}${e.capabilities?.unit ? ` · ${e.capabilities.unit}` : ''}`;
  const PRICE = priceUnit(kind);
  const priceable = !['solar', 'battery', 'rain'].includes(kind);
  const many = $derived(l.index.length > 1);

  const number = (v) => (v === '' || v == null || Number.isNaN(Number(v)) ? undefined : Number(v));
  async function save() {
    busy = true;
    const out = $state.snapshot(l);
    out.index = out.index.filter((i) => i.entity).map((i) => ({ ...i, price: number(i.price) }));
    out.price = number(out.price);
    out.off_price = out.off_hours.length ? number(out.off_price) : undefined;
    out.low_at = number(out.low_at);
    if (out.tank) for (const k of ['capacity', 'height', 'gap', 'tare']) out.tank[k] = number(out.tank[k]) ?? 0;
    await onsave(out);
    busy = false;
  }
  const first = (v) => (l.index = v ? [{ label: '', ...l.index[0], entity: v }, ...l.index.slice(1)] : l.index.slice(1));
</script>

<Sheet title={l.name || KINDS[kind].name} {onclose}>
  <label class="field"><span>{tr("Nom")}</span><input class="input" bind:value={l.name} maxlength="40" placeholder={kind === 'device' ? tr("Chauffe-eau, congélateur…") : ''} /></label>

  {#if tank}
    <label class="field">
      <span>{tr("Capteur de niveau")}</span>
      <select class="input" bind:value={l.level}>
        <option value={undefined}>{options.level.length ? tr("Choisir…") : tr("Aucun capteur de niveau trouvé")}</option>
        {#each options.level as e (e.entity_id)}<option value={e.entity_id}>{where(e)}</option>{/each}
      </select>
    </label>
    <div class="two">
      <label class="field"><span>{full}</span><input class="input num" type="number" min="0" step="any" bind:value={l.tank.capacity} /></label>
      {#if weight}<label class="field"><span>{tr("Poids à vide (kg)")}</span><input class="input num" type="number" min="0" step="any" bind:value={l.tank.tare} /></label>{/if}
      {#if height}<label class="field"><span>{tr("Hauteur intérieure (cm)")}</span><input class="input num" type="number" min="0" step="any" bind:value={l.tank.height} /></label>{/if}
    </div>
    {#if height}
      <label class="field">
        <span>{tr("Forme")}</span>
        <select class="input" bind:value={l.tank.shape}>
          <option value="upright">{tr("Droite : aussi large en bas qu'en haut")}</option>
          <option value="lying">{tr("Cylindre couché")}</option>
        </select>
      </label>
      <label class="check"><input type="checkbox" bind:checked={l.tank.from_top} /> {tr("Le capteur est en haut et mesure le vide (ultrasons)")}</label>
      {#if l.tank.from_top}<label class="field"><span>{tr("Du capteur au niveau plein (cm)")}</span><input class="input num" type="number" min="0" step="any" bind:value={l.tank.gap} /></label>{/if}
    {/if}
    <label class="field"><span>{tr("Prévenir quand il reste moins de (%)")}</span><input class="input num" type="number" min="1" max="90" bind:value={l.low_at} placeholder={tr("jamais")} /></label>
  {/if}

  {#if !tank || options.power.length || options.index.length}
    {#if tank}<p class="muted">{tr("Facultatif : un débitmètre à la sortie de la cuve compte plus juste que la baisse du niveau.")}</p>{/if}
    <label class="field">
      <span>{LABELS.index}</span>
      <select class="input" value={l.index[0]?.entity ?? ''} onchange={(e) => first(e.currentTarget.value)}>
        <option value="">{tr("Aucun")}</option>
        {#each options.index as e (e.entity_id)}<option value={e.entity_id}>{where(e)}</option>{/each}
      </select>
    </label>
    {#each l.index as x, i (i)}
      {#if many}
        <div class="tier">
          <input class="input" bind:value={x.label} placeholder={tr("Index {n}", { n: i + 1 })} aria-label={tr("Nom de l'index {n}", { n: i + 1 })} />
          <input class="input num" type="number" min="0" step="any" bind:value={x.price} placeholder="{currency}/{PRICE}" aria-label={tr("Prix de l'index {n}", { n: i + 1 })} />
          <button type="button" onclick={() => (l.index = l.index.filter((_, k) => k !== i))} aria-label={tr("Retirer")}><Icon name="close" size={16} /></button>
        </div>
      {/if}
    {/each}
    {#if electric && l.index[0]?.entity && l.index.length < 6 && options.index.some((e) => !l.index.some((i) => i.entity === e.entity_id))}
      <label class="field">
        <span class="sr">{tr("Ajouter un index")}</span>
        <select class="input" value="" onchange={(e) => { l.index.push({ entity: e.currentTarget.value, label: '' }); e.currentTarget.value = ''; }}>
          <option value="" disabled>{tr("+ Un autre index (heures pleines, creuses…)")}</option>
          {#each options.index.filter((e) => !l.index.some((i) => i.entity === e.entity_id)) as e (e.entity_id)}<option value={e.entity_id}>{where(e)}</option>{/each}
        </select>
      </label>
    {/if}
    <label class="field">
      <span>{LABELS.power}</span>
      <select class="input" value={l.power ?? ''} onchange={(e) => (l.power = e.currentTarget.value || undefined)}>
        <option value="">{tr("Aucun")}</option>
        {#each options.power as e (e.entity_id)}<option value={e.entity_id}>{where(e)}</option>{/each}
      </select>
    </label>
    {#if !tank}<p class="muted">{tr("Un des deux suffit. L'index est plus juste : il ne perd rien quand la box est éteinte.")}</p>{/if}
  {/if}

  {#if priceable}
    <h3>{tr("Prix")}</h3>
    {#if many}<p class="muted">{tr("Un prix par index, ci-dessus. Celui-ci sert pour les index sans prix.")}</p>{/if}
    <label class="field"><span>{currency} / {PRICE}</span><input class="input num" type="number" min="0" step="any" bind:value={l.price} placeholder={tr("facultatif")} /></label>
    {#if electric && !many}
      <label class="check"><input type="checkbox" checked={l.off_hours.length > 0} onchange={(e) => (l.off_hours = e.currentTarget.checked ? ['22:30-06:30'] : [])} /> {tr("Heures creuses")}</label>
      {#if l.off_hours.length}
        {#each l.off_hours as h, i (i)}
          {@const [a, b] = h.split('-')}
          <div class="span">
            <input class="input num" type="time" value={a} onchange={(e) => (l.off_hours[i] = `${e.currentTarget.value}-${l.off_hours[i].split('-')[1]}`)} aria-label={tr("Début des heures creuses")} />
            <span>{tr("à")}</span>
            <input class="input num" type="time" value={b} onchange={(e) => (l.off_hours[i] = `${l.off_hours[i].split('-')[0]}-${e.currentTarget.value}`)} aria-label={tr("Fin des heures creuses")} />
            <button type="button" onclick={() => (l.off_hours = l.off_hours.filter((_, k) => k !== i))} aria-label={tr("Retirer")}><Icon name="close" size={16} /></button>
          </div>
        {/each}
        {#if l.off_hours.length < 4}<button class="link" type="button" onclick={() => l.off_hours.push('12:30-14:30')}>{tr("+ Une autre plage")}</button>{/if}
        <label class="field"><span>{tr("Prix en heures creuses ({c} / {u})", { c: currency, u: PRICE })}</span><input class="input num" type="number" min="0" step="any" bind:value={l.off_price} /></label>
      {/if}
    {/if}
  {/if}

  <div class="foot">
    <button class="btn" disabled={!ok || busy} onclick={save}>{tr("Enregistrer")}</button>
    {#if ondelete}<button class="btn danger" disabled={busy} onclick={() => (sure ? ondelete() : (sure = true))}>{sure ? tr("Oui, avec ses totaux") : tr("Supprimer")}</button>{/if}
  </div>
</Sheet>

<style>
  .two {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
    gap: 0 12px;
  }

  .muted {
    margin: -6px 0 14px;
    font-size: 14px;
    color: var(--muted);
  }

  h3 {
    margin: 18px 0 10px;
    font-size: 17px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 14px;
  }

  .check input {
    flex: none;
    width: 20px;
    height: 20px;
    accent-color: var(--ink);
  }

  .tier,
  .span {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
  }

  .tier .num {
    flex: 0 0 110px;
  }

  .tier button,
  .span button {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 44px;
    color: var(--muted);
  }

  .tier:last-of-type {
    margin-bottom: 16px;
  }

  .sr {
    position: absolute;
    clip-path: inset(50%);
  }

  .link {
    margin: 2px 0 14px;
    font-weight: 600;
    color: var(--focus);
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: 10px;
  }
</style>

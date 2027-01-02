<script>
  // La page électricité toute faite : maintenant, aujourd'hui, le mois, l'année, et qui consomme.
  import { onMount } from 'svelte';
  import { tr } from '../../lib/i18n.js';
  import { home, isAdmin, loadUsage } from '../../lib/store.svelte.js';
  import { amount, houseNow, linesOf, livePower, money, power, series, sum, topConsumers } from '../../lib/usage.js';
  import Icon from '../Icon.svelte';
  import PageHead from '../PageHead.svelte';
  import UsageChart from './UsageChart.svelte';

  let { onback, onsettings } = $props();
  onMount(loadUsage);

  const u = $derived(home.usage);
  const lines = $derived(linesOf(u, 'energy'));
  const grid = $derived(lines.filter((l) => l.kind === 'grid'));
  const solar = $derived(lines.filter((l) => l.kind === 'solar'));
  const battery = $derived(lines.filter((l) => l.kind === 'battery'));
  const devices = $derived(lines.filter((l) => l.kind === 'device'));
  const live = $derived(houseNow(u, home.entities));
  const priced = $derived(grid.some((l) => l.priced));
  const silent = $derived(lines.filter((l) => l.live.silent));

  let what = $state('hours');
  let euros = $state(false);
  let source = $state('grid');
  const chosen = $derived(source === 'solar' && solar.length ? solar : grid.length ? grid : lines.slice(0, 1));
  const col = $derived(euros && priced && source !== 'solar' ? 1 : 0);
  const data = $derived(series(chosen, what).map((x) => ({ d: x.d, v: x.v[col] })));
  const text = $derived((v) => (col ? money(v, u.currency) : amount(v, 'kWh')));
  const current = $derived(what === 'hours' ? new Date(home.now).getHours() : data.length - 1);
  const total = $derived(data.reduce((a, x) => a + x.v, 0));
  const RANGES = [
    { id: 'hours', label: tr("Jour") },
    { id: 'days', label: tr("31 jours") },
    { id: 'months', label: tr("12 mois") },
  ];
  const top = $derived(topConsumers(u, home.entities, 8));
  const most = $derived(Math.max(1, ...top.map((t) => t.now.v)));
  const day = $derived(sum(grid, 'today'));
  const before = $derived(sum(grid, 'yesterday'));
  const month = $derived(sum(grid, 'month'));
  const last = $derived(sum(grid, 'last_month'));
</script>

<PageHead title={tr("Électricité")} {onback} {onsettings} label={tr("Réglages de l'électricité")} />

{#if !u}
  <p class="muted">{tr("Chargement…")}</p>
{:else if !lines.length}
  <section class="card start">
    <Icon name="bolt" size={40} />
    <h2>{u.found ? tr("Un compteur vous attend") : tr("Rien à mesurer pour l'instant")}</h2>
    <p>{u.found ? tr("Heim a reconnu un module sur votre compteur : un appui suffit pour l'utiliser.") : tr("Ajoutez votre compteur, vos panneaux ou une prise qui mesure.")}</p>
    {#if isAdmin()}<button class="btn" onclick={onsettings}>{u.found ? tr("Voir") : tr("Ajouter")}</button>{/if}
  </section>
{:else}
  {#if grid.length || solar.length}
    <section class="card now">
      <div class="house">
        <span>{live.solar && live.grid ? tr("La maison consomme") : tr("En ce moment")}</span>
        <strong class="num">{live.home ? power(live.home.v, live.home.unit) : '–'}</strong>
      </div>
      {#if solar.length || battery.length}
        <dl>
          {#if live.grid}<div><dt><Icon name="bolt" size={17} /> {live.grid.v < 0 ? tr("Renvoyé au réseau") : tr("Pris au réseau")}</dt><dd class="num">{power(Math.abs(live.grid.v), live.grid.unit)}</dd></div>{/if}
          {#if live.solar}<div><dt><Icon name="sun" size={17} /> {tr("Solaire")}</dt><dd class="num">{power(live.solar.v, live.solar.unit)}</dd></div>{/if}
          {#each battery as b (b.id)}{@const p = livePower(home.entities[b.power_entity])}{#if p}<div><dt><Icon name="battery" size={17} /> {b.name}</dt><dd class="num">{power(p.v, p.unit)}</dd></div>{/if}{/each}
        </dl>
      {/if}
    </section>
  {/if}
  {#if silent.length}<p class="note"><Icon name="alert" size={17} /> {tr("Ne répond plus : {v}", { v: silent.map((l) => l.name).join(', ') })}</p>{/if}

  {#if grid.length}
    <div class="two">
      <section class="card stat">
        <span>{tr("Aujourd'hui")}</span>
        <strong class="num">{amount(day[0], 'kWh')}</strong>
        {#if priced}<b class="num">{money(day[1], u.currency)}</b>{/if}
        <small class="num">{tr("Hier {v}", { v: amount(before[0], 'kWh') })}</small>
      </section>
      <section class="card stat">
        <span>{tr("Ce mois-ci")}</span>
        <strong class="num">{amount(month[0], 'kWh')}</strong>
        {#if priced}<b class="num">{money(month[1], u.currency)}</b>{/if}
        <small class="num">{tr("Mois dernier {v}", { v: amount(last[0], 'kWh') })}</small>
      </section>
    </div>
  {/if}

  <section class="card graph">
    <div class="tools">
      <div class="seg" role="group" aria-label={tr("Période")}>
        {#each RANGES as r (r.id)}<button class:on={what === r.id} aria-pressed={what === r.id} onclick={() => (what = r.id)}>{r.label}</button>{/each}
      </div>
      {#if priced && source !== 'solar'}
        <div class="seg" role="group" aria-label={tr("Unité")}>
          <button class:on={!euros} aria-pressed={!euros} onclick={() => (euros = false)}>kWh</button>
          <button class:on={euros} aria-pressed={euros} onclick={() => (euros = true)}>{u.currency}</button>
        </div>
      {/if}
    </div>
    {#if solar.length && grid.length}
      <div class="seg wide" role="group" aria-label={tr("Source")}>
        <button class:on={source !== 'solar'} aria-pressed={source !== 'solar'} onclick={() => (source = 'grid')}>{tr("Réseau")}</button>
        <button class:on={source === 'solar'} aria-pressed={source === 'solar'} onclick={() => (source = 'solar')}>{tr("Solaire")}</button>
      </div>
    {/if}
    {#key what + source + col}<div class="plot"><UsageChart {data} k={what} {text} {current} /></div>{/key}
    <p class="muted num">{tr("Total : {v}", { v: text(total) })}</p>
  </section>

  {#if top.length}
    <h2>{tr("Plus gros consommateurs")}</h2>
    <section class="card list">
      {#each top as t (t.id)}
        <div class="row">
          <span class="name">{t.name}{#if t.room}<small>{t.room}</small>{/if}</span>
          <span class="track" aria-hidden="true"><i style:width="{(t.now.v / most) * 100}%"></i></span>
          <strong class="num">{power(t.now.v, t.now.unit)}</strong>
        </div>
      {/each}
    </section>
  {/if}

  {#if devices.length}
    <h2>{tr("Appareils suivis")}</h2>
    <section class="card list">
      {#each devices as d (d.id)}
        <div class="row">
          <span class="name">{d.name}<small class="num">{tr("{v} ce mois-ci", { v: amount(d.month[0], 'kWh') })}{d.priced ? ` · ${money(d.month[1], u.currency)}` : ''}</small></span>
          <strong class="num">{amount(d.today[0], 'kWh')}<small>{tr("Aujourd'hui")}</small></strong>
        </div>
      {/each}
    </section>
  {/if}
{/if}

<style>
  h2 {
    margin: 18px 0 8px;
    font-size: 17px;
  }

  .muted {
    color: var(--muted);
  }

  .card {
    margin-bottom: 10px;
    border-radius: var(--radius-tile);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .start {
    display: grid;
    justify-items: center;
    gap: 6px;
    padding: 34px 20px;
    text-align: center;
    color: var(--muted);
  }

  .start h2 {
    margin: 6px 0 0;
    color: var(--ink);
  }

  .start p {
    margin: 0 0 10px;
    max-width: 340px;
  }

  .now {
    padding: 18px;
  }

  .house {
    display: grid;
  }

  .house span {
    color: var(--muted);
  }

  .house strong {
    font-size: 52px;
    line-height: 1.05;
    font-weight: 600;
    letter-spacing: -0.03em;
  }

  dl {
    display: grid;
    gap: 6px;
    margin: 14px 0 0;
  }

  dl div {
    display: flex;
    justify-content: space-between;
  }

  dt {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
  }

  dd {
    margin: 0;
    font-weight: 600;
  }

  .note {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 4px 10px;
    font-size: 14px;
    color: var(--alert);
  }

  .two {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0 10px;
  }

  .stat {
    display: grid;
    padding: 14px 16px;
    line-height: 1.3;
  }

  .stat span,
  .stat small {
    color: var(--muted);
  }

  .stat strong {
    font-size: 24px;
    letter-spacing: -0.02em;
  }

  .stat small {
    margin-top: 4px;
  }

  .graph {
    padding: 14px;
  }

  .tools {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .seg {
    display: flex;
    padding: 3px;
    border-radius: 12px;
    background: var(--surface-2);
  }

  .seg button {
    min-height: 36px;
    padding: 0 12px;
    border-radius: 10px;
    font-size: 14px;
    font-weight: 600;
    color: var(--muted);
  }

  .seg.wide {
    margin-top: 8px;
  }

  .seg.wide button {
    flex: 1;
  }

  .seg button.on {
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow);
  }

  .plot {
    height: 190px;
    margin-top: 10px;
  }

  .graph > p {
    margin: 8px 0 0;
    font-size: 14px;
  }

  .list {
    padding: 6px 16px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 50px;
  }

  .row + .row {
    border-top: 1px solid var(--line);
  }

  .name {
    flex: 1.6;
    min-width: 0;
    display: grid;
    line-height: 1.25;
  }

  .row small {
    display: block;
    font-size: 13px;
    font-weight: 400;
    color: var(--muted);
  }

  .row strong {
    min-width: 70px;
    text-align: right;
    line-height: 1.25;
  }

  .track {
    flex: 1;
    height: 6px;
    border-radius: 3px;
    background: var(--surface-2);
  }

  .track i {
    display: block;
    height: 100%;
    border-radius: 3px;
    background: var(--focus);
  }
</style>

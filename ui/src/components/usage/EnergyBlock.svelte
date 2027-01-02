<script>
  // Les tuiles de l'électricité. Les puissances viennent des capteurs, en direct ; les totaux du
  // serveur, toutes les cinq minutes.
  import { tr } from '../../lib/i18n.js';
  import { home } from '../../lib/store.svelte.js';
  import { amount, houseNow, linesOf, money, power, series, sum, topConsumers } from '../../lib/usage.js';
  import Icon from '../Icon.svelte';
  import UsageChart from './UsageChart.svelte';

  let { kind, w = 2, h = 2 } = $props();

  const u = $derived(home.usage);
  const lines = $derived(linesOf(u, 'energy'));
  const grid = $derived(lines.filter((l) => l.kind === 'grid'));
  const solar = $derived(lines.filter((l) => l.kind === 'solar'));
  const live = $derived(houseNow(u, home.entities));
  const priced = $derived(grid.some((l) => l.priced));
  const flat = $derived(h === 1);
  const mini = $derived(w === 1);
  const hour = $derived(new Date(home.now).getHours());

  // Chaque tuile à chiffre : une icône, un grand nombre, une ligne dessous.
  const view = $derived.by(() => {
    const day = sum(grid, 'today');
    const month = sum(grid, 'month');
    switch (kind) {
      case 'energy_now':
        return { icon: 'bolt', big: live.home ? power(live.home.v, live.home.unit) : '–', sub: live.solar ? tr("dont {v} solaires", { v: power(live.solar.v) }) : tr("En ce moment") };
      case 'energy_today':
        return { icon: 'bolt', big: amount(day[0], 'kWh'), sub: priced ? tr("{v} aujourd'hui", { v: money(day[1], u?.currency) }) : tr("Hier {v}", { v: amount(sum(grid, 'yesterday')[0], 'kWh') }) };
      case 'energy_month':
        return { icon: 'bolt', big: priced ? money(month[1], u?.currency) : amount(month[0], 'kWh'), sub: priced ? tr("{v} ce mois-ci", { v: amount(month[0], 'kWh') }) : tr("Ce mois-ci") };
      case 'energy_solar':
        return { icon: 'sun', big: live.solar ? power(live.solar.v, live.solar.unit) : '–', sub: tr("{v} aujourd'hui", { v: amount(sum(solar, 'today')[0], 'kWh') }) };
      default:
        return null;
    }
  });
  const ready = $derived(kind === 'energy_top' ? true : kind === 'energy_solar' ? solar.length > 0 : grid.length > 0);
  const top = $derived(kind === 'energy_top' ? topConsumers(u, home.entities, Math.max(1, Math.round(h * 2) - (flat ? 1 : 0))) : []);
  const most = $derived(Math.max(1, ...top.map((t) => t.now.v)));
</script>

{#if !ready}
  <div class="empty"><Icon name="bolt" size={22} />{#if !mini}<span>{kind === 'energy_solar' ? tr("Ajoutez vos panneaux dans Réglages, Sources") : tr("Ajoutez votre compteur dans Réglages, Sources")}</span>{/if}</div>
{:else if view}
  <div class="cell" class:flat class:mini>
    <span class="ic"><Icon name={view.icon} size={flat ? 26 : 30} /></span>
    <div class="main"><strong class="num">{view.big}</strong>{#if !mini}<span class="num">{view.sub}</span>{/if}</div>
  </div>
{:else if kind === 'energy_chart'}
  <div class="pad"><UsageChart data={series(grid, 'hours').map((x) => ({ d: x.d, v: x.v[0] }))} k="hours" text={(v) => amount(v, 'kWh')} current={hour} mini /></div>
{:else if kind === 'energy_top'}
  {#if !top.length}
    <div class="empty"><Icon name="plug" size={22} /><span>{tr("Rien ne tire en ce moment (ou aucune prise ne mesure).")}</span></div>
  {:else}
    <ul class:flat>
      {#each top as t (t.id)}
        <li>
          <span class="name">{t.name}</span>
          <span class="track" aria-hidden="true"><i style:width="{(t.now.v / most) * 100}%"></i></span>
          <strong class="num">{power(t.now.v, t.now.unit)}</strong>
        </li>
      {/each}
    </ul>
  {/if}
{/if}

<style>
  .empty {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 100%;
    padding: 0 14px;
    color: var(--muted);
    line-height: 1.25;
  }

  .cell {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    height: 100%;
    padding: 14px 16px;
  }

  .cell.flat {
    flex-direction: row;
    align-items: center;
    justify-content: flex-start;
    gap: 12px;
    padding: 0 14px;
  }

  .cell.mini {
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    padding: 4px;
  }

  .ic {
    color: var(--muted);
  }

  .main {
    display: grid;
    line-height: 1.15;
    min-width: 0;
  }

  .main strong {
    font-size: 28px;
    font-weight: 600;
    letter-spacing: -0.02em;
    white-space: nowrap;
  }

  .main span {
    font-size: 14px;
    color: var(--muted);
  }

  .flat .main strong {
    font-size: 21px;
  }

  .mini .main strong {
    font-size: 14px;
  }

  .pad {
    height: 100%;
    padding: 12px 14px 8px;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 8px 16px;
    height: 100%;
    display: grid;
    align-content: space-evenly;
  }

  li {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(30px, 1fr) auto;
    align-items: center;
    gap: 12px;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .track {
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

  li strong {
    min-width: 66px;
    text-align: right;
  }
</style>

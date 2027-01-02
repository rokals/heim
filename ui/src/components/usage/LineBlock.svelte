<script>
  // Une ligne d'eau, de fioul ou de gaz en tuile : ce qui reste dans la cuve, ou ce qui est passé.
  import { tr } from '../../lib/i18n.js';
  import { home } from '../../lib/store.svelte.js';
  import { KINDS, amount, isTank, linesOf, livePower, money, power } from '../../lib/usage.js';
  import Icon from '../Icon.svelte';
  import TankIcon from './TankIcon.svelte';

  let { line: id, w = 2, h = 2 } = $props();

  const all = $derived(linesOf(home.usage, 'fluids'));
  const l = $derived(all.find((x) => x.id === id) ?? (id ? null : all[0]));
  const flat = $derived(h === 1);
  const mini = $derived(w === 1);
  const tank = $derived(l && isTank(l.kind));
  const flow = $derived(livePower(home.entities[l?.power_entity]));
  const big = $derived(!l ? '' : tank ? (l.live.percent != null ? `${Math.round(l.live.percent)} %` : amount(l.live.left, l.unit)) : amount(l.today[0], l.unit));
  const sub = $derived(
    !l
      ? ''
      : tank
        ? [l.live.percent != null && l.live.left != null && amount(l.live.left, l.unit), l.days_left != null && !flat && tr("{n} jours", { n: l.days_left })].filter(Boolean).join(' · ')
        : flow && flow.v > 0
          ? tr("coule : {v}", { v: power(flow.v, flow.unit) })
          : l.priced
            ? tr("{v} ce mois-ci", { v: money(l.month[1], home.usage.currency) })
            : tr("{v} ce mois-ci", { v: amount(l.month[0], l.unit) }),
  );
</script>

{#if !l}
  <div class="empty"><Icon name="drop" size={22} />{#if !mini}<span>{tr("Eau, fioul ou gaz : à ajouter dans Réglages, Sources")}</span>{/if}</div>
{:else}
  <div class="cell" class:flat class:mini>
    <span class="ic">{#if tank}<TankIcon percent={l.live.percent} kind={l.kind} size={mini ? 30 : flat ? 42 : 58} low={l.low_at != null && l.live.percent <= l.low_at} />{:else}<Icon name={KINDS[l.kind].icon} size={flat ? 26 : 30} />{/if}</span>
    <div class="main">
      <strong class="num">{l.live.silent && tank ? '–' : big}</strong>
      {#if !mini}<span class="name">{l.name}</span>{#if !flat && sub}<span class="num">{sub}</span>{/if}{/if}
    </div>
  </div>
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
    min-width: 0;
    line-height: 1.2;
  }

  .main strong {
    font-size: 27px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  .main span {
    font-size: 14px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .main .name {
    color: var(--ink);
  }

  .flat .main strong {
    font-size: 21px;
  }

  .mini .main strong {
    font-size: 14px;
  }
</style>

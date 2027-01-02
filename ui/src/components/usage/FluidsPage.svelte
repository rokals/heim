<script>
  // Eau, fioul et gaz : une carte par ligne. Une cuve montre ce qui reste, un compteur ce qui passe.
  import { onMount } from 'svelte';
  import { tr, locale } from '../../lib/i18n.js';
  import { home, isAdmin, loadUsage } from '../../lib/store.svelte.js';
  import { KINDS, amount, isTank, linesOf, livePower, money, power, series } from '../../lib/usage.js';
  import Icon from '../Icon.svelte';
  import PageHead from '../PageHead.svelte';
  import TankIcon from './TankIcon.svelte';
  import UsageChart from './UsageChart.svelte';

  let { onback, onsettings } = $props();
  onMount(loadUsage);

  const u = $derived(home.usage);
  const lines = $derived(linesOf(u, 'fluids'));
  let what = $state({});
  const RANGES = [
    { id: 'hours', label: tr("Jour") },
    { id: 'days', label: tr("31 jours") },
    { id: 'months', label: tr("12 mois") },
  ];
  const range = (l) => what[l.id] ?? 'days';
  const date = (t) => new Date(t * 1000).toLocaleDateString(locale(), { day: 'numeric', month: 'long' });
  const runs = (l) => (l.days_left > 365 ? tr("plus d'un an") : tr("{n} jours", { n: l.days_left }));

  // L'eau de récupération ne coûte rien : ce qu'elle a évité de payer, au prix de l'eau courante.
  const water = $derived(lines.find((l) => l.kind === 'water' && l.priced && l.month[0] > 0));
  const saved = (l) => (l.kind === 'rain' && water && l.month[0] > 0 ? (l.month[0] * water.month[1]) / water.month[0] : 0);
</script>

<PageHead title={tr("Eau, fioul et gaz")} {onback} {onsettings} label={tr("Réglages de l'eau, du fioul et du gaz")} />

{#if !u}
  <p class="muted">{tr("Chargement…")}</p>
{:else if !lines.length}
  <section class="card start">
    <Icon name="drop" size={40} />
    <h2>{tr("Rien à mesurer pour l'instant")}</h2>
    <p>{tr("Ajoutez un compteur d'eau ou de gaz, une cuve, une bouteille : autant de lignes que vous voulez.")}</p>
    {#if isAdmin()}<button class="btn" onclick={onsettings}>{tr("Ajouter")}</button>{/if}
  </section>
{:else}
  {#each lines as l (l.id)}
    {@const flow = livePower(home.entities[l.power_entity])}
    {@const k = range(l)}
    {@const data = series([l], k).map((x) => ({ d: x.d, v: x.v[0] }))}
    <section class="card">
      <div class="top">
        {#if isTank(l.kind)}
          <TankIcon percent={l.live.percent} kind={l.kind} size={84} low={l.low_at != null && l.live.percent != null && l.live.percent <= l.low_at} />
          <div class="main">
            <h2>{l.name}</h2>
            <strong class="num">{l.live.percent != null ? `${Math.round(l.live.percent)} %` : amount(l.live.left, l.unit)}</strong>
            {#if l.live.left != null && l.live.percent != null}<span class="num">{l.capacity ? tr("{v} sur {c}", { v: amount(l.live.left, l.unit), c: amount(l.capacity, l.unit) }) : amount(l.live.left, l.unit)}</span>{/if}
          </div>
        {:else}
          <span class="ic"><Icon name={KINDS[l.kind].icon} size={30} /></span>
          <div class="main">
            <h2>{l.name}</h2>
            <strong class="num">{amount(l.today[0], l.unit)}</strong>
            <span>{flow && flow.v > 0 ? tr("coule : {v}", { v: power(flow.v, flow.unit) }) : tr("Aujourd'hui")}</span>
          </div>
        {/if}
      </div>
      {#if l.live.silent}<p class="note"><Icon name="alert" size={17} /> {tr("Un de ses capteurs ne répond plus.")}</p>{/if}
      <dl>
        {#if l.days_left != null}<div><dt>{tr("À ce rythme, il en reste pour")}</dt><dd class="num">{runs(l)}</dd></div>{/if}
        {#if isTank(l.kind)}<div><dt>{tr("Aujourd'hui")}</dt><dd class="num">{amount(l.today[0], l.unit)}</dd></div>{/if}
        {#if !isTank(l.kind)}<div><dt>{tr("Hier")}</dt><dd class="num">{amount(l.yesterday[0], l.unit)}</dd></div>{/if}
        <div><dt>{tr("Ce mois-ci")}</dt><dd class="num">{amount(l.month[0], l.unit)}{l.priced ? ` · ${money(l.month[1], u.currency)}` : ''}</dd></div>
        {#if saved(l) > 0}<div><dt>{tr("Économisé ce mois-ci")}</dt><dd class="num">{money(saved(l), u.currency)}</dd></div>{/if}
        {#if l.filled}<div><dt>{tr("Dernier remplissage")}</dt><dd>{date(l.filled)}</dd></div>{/if}
      </dl>
      <div class="seg" role="group" aria-label={tr("Période")}>
        {#each RANGES as r (r.id)}<button class:on={k === r.id} aria-pressed={k === r.id} onclick={() => (what[l.id] = r.id)}>{r.label}</button>{/each}
      </div>
      {#key k}<div class="plot"><UsageChart {data} {k} text={(v) => amount(v, l.unit)} current={k === 'hours' ? new Date(home.now).getHours() : data.length - 1} /></div>{/key}
    </section>
  {/each}
{/if}

<style>
  .muted {
    color: var(--muted);
  }

  .card {
    margin-bottom: 12px;
    padding: 16px;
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
    margin-top: 6px;
    color: var(--ink);
  }

  .start p {
    margin: 0 0 10px;
    max-width: 340px;
  }

  h2 {
    margin: 0;
    font-size: 17px;
  }

  .top {
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .ic {
    display: grid;
    place-items: center;
    width: 60px;
    height: 60px;
    border-radius: 18px;
    background: var(--surface-2);
    color: var(--muted);
  }

  .main {
    display: grid;
    line-height: 1.2;
  }

  .main strong {
    font-size: 36px;
    line-height: 1.1;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  .main span {
    color: var(--muted);
  }

  .note {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 12px 0 0;
    font-size: 14px;
    color: var(--alert);
  }

  dl {
    display: grid;
    gap: 6px;
    margin: 14px 0;
  }

  dl div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }

  dt {
    color: var(--muted);
  }

  dd {
    margin: 0;
    font-weight: 600;
    text-align: right;
  }

  .seg {
    display: flex;
    padding: 3px;
    border-radius: 12px;
    background: var(--surface-2);
  }

  .seg button {
    flex: 1;
    min-height: 36px;
    border-radius: 10px;
    font-size: 14px;
    font-weight: 600;
    color: var(--muted);
  }

  .seg button.on {
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow);
  }

  .plot {
    height: 150px;
    margin-top: 8px;
  }
</style>

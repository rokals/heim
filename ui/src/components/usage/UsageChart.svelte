<script>
  // Des barres : la journée, le mois ou l'année. On touche une barre pour lire sa valeur.
  import { barLabel } from '../../lib/usage.js';

  /** data : [{ d, v }] ; k : hours, days ou months ; text : v → « 3,2 kWh ». */
  let { data = [], k = 'hours', text, current = -1, mini = false } = $props();

  let picked = $state(null);
  const max = $derived(Math.max(...data.map((x) => x.v), 0));
  const shown = $derived(picked != null && data[picked] ? picked : null);
  // Quatre ou cinq repères suffisent sous les barres.
  const step = $derived({ hours: 6, days: 7, months: 1 }[k] ?? 1);
</script>

<div class="chart" class:mini>
  {#if !mini}<p class="read num" aria-live="polite">{#if shown != null}{barLabel(k, data[shown].d)} : <strong>{text(data[shown].v)}</strong>{/if}</p>{/if}
  <div class="bars" role="group">
    {#each data as x, i (x.d)}
      {#if mini}
        <span class="bar" class:now={i === current}><i style:height="{max ? (x.v / max) * 100 : 0}%"></i></span>
      {:else}
        <button class="bar" class:now={i === current} class:on={i === shown} aria-label="{barLabel(k, x.d)} : {text(x.v)}" onclick={() => (picked = picked === i ? null : i)}>
          <i style:height="{max ? (x.v / max) * 100 : 0}%"></i>
        </button>
      {/if}
    {/each}
  </div>
  <div class="marks" aria-hidden="true">
    {#each data as x, i (x.d)}<span>{i % step === 0 ? barLabel(k, x.d).replace('.', '') : ''}</span>{/each}
  </div>
</div>

<style>
  .chart {
    display: grid;
    grid-template-rows: auto 1fr auto;
    height: 100%;
    min-height: 0;
  }

  .chart.mini {
    grid-template-rows: 1fr auto;
  }

  .read {
    margin: 0;
    min-height: 24px;
    font-size: 15px;
    color: var(--muted);
  }

  .read strong {
    color: var(--ink);
  }

  .bars {
    display: flex;
    gap: 2px;
    min-height: 0;
    border-bottom: 1.5px solid var(--line);
  }

  .bar {
    flex: 1;
    display: flex;
    align-items: flex-end;
    min-width: 0;
    height: 100%;
  }

  .bar i {
    width: 100%;
    min-height: 1px;
    border-radius: 3px 3px 0 0;
    background: var(--focus);
    opacity: 0.72;
  }

  .bar.now i,
  .bar.on i {
    opacity: 1;
  }

  .bar.on {
    background: var(--surface-2);
  }

  .marks {
    display: flex;
    gap: 2px;
    padding-top: 4px;
    font-size: 11px;
    color: var(--muted);
  }

  .marks span {
    flex: 1;
    width: 0;
    white-space: nowrap;
  }
</style>

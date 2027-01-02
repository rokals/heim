<script>
  // « Sources » : d'où viennent les données que Heim montre sur ses pages toutes faites. Une ligne
  // par sujet, le détail derrière : la page reste courte quel que soit le nombre de sujets.
  import { tr } from '../../lib/i18n.js';
  import { home } from '../../lib/store.svelte.js';
  import Icon from '../Icon.svelte';
  import SourceUsage from './SourceUsage.svelte';
  import SourceWeather from './SourceWeather.svelte';
  import { linesOf } from '../../lib/usage.js';

  let { detail = '', onnavigate } = $props();

  const w = $derived(home.weather);
  const weatherHint = $derived(
    !w ? '' : !w.located ? tr("Indiquez d'abord où est la maison") : w.source?.name || (w.measured?.length ? tr("Votre station") : w.has_source ? tr("En attente des prévisions…") : tr("Aucune source")),
  );
  const names = (topic) => linesOf(home.usage, topic).map((l) => l.name).join(', ');
  const ROWS = $derived([
    { id: 'meteo', icon: 'cloud', label: tr("Météo"), hint: weatherHint },
    { id: 'electricite', icon: 'bolt', label: tr("Électricité"), hint: home.usage?.found ? tr("Un compteur reconnu vous attend") : names('energy') || tr("Compteur, panneaux, prises : rien encore") },
    { id: 'eau', icon: 'drop', label: tr("Eau, fioul et gaz"), hint: names('fluids') || tr("Compteurs et cuves : rien encore") },
  ]);
</script>

{#if detail === 'meteo'}
  <SourceWeather {onnavigate} />
{:else if detail === 'electricite'}
  <SourceUsage topic="energy" />
{:else if detail === 'eau'}
  <SourceUsage topic="fluids" />
{:else}
  <p class="muted">{tr("Choisissez d'où viennent les données. Heim s'occupe de la page, des tuiles et des alertes.")}</p>
  <ul>
    {#each ROWS as r (r.id)}
      <li>
        <button onclick={() => onnavigate(`sources/${r.id}`)}>
          <span class="ic"><Icon name={r.icon} size={20} /></span>
          <span class="txt"><strong>{r.label}</strong><span>{r.hint}</span></span>
          <span class="chev" aria-hidden="true">›</span>
        </button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  li button {
    display: flex;
    align-items: center;
    gap: 14px;
    width: 100%;
    padding: 12px 2px;
    text-align: left;
    border-bottom: 1px solid var(--line);
  }

  .ic {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 12px;
    background: var(--surface-2);
    color: var(--muted);
  }

  .txt {
    flex: 1;
    display: grid;
  }

  .txt span {
    font-size: 14px;
    color: var(--muted);
  }

  .chev {
    font-size: 22px;
    color: var(--muted);
  }
</style>

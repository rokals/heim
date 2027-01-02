<script>
  // La page météo toute faite. Chaque bloc existe aussi en tuile pour l'accueil.
  import { tr } from '../../lib/i18n.js';
  import { home, isAdmin } from '../../lib/store.svelte.js';
  import { clockTime, momentLabel, windUnit } from '../../lib/weather.js';
  import Icon from '../Icon.svelte';
  import WeatherBlock from './WeatherBlock.svelte';

  let { onsettings, onlocation, onback } = $props();

  const w = $derived(home.weather);
  const some = $derived((w?.alerts?.length ?? 0) + (w?.official?.items?.length ?? 0) > 0);
  const ago = $derived(w?.updated ? (home.now / 1000 - w.updated > 12 * 3600 ? momentLabel(w.updated, home.now) : clockTime(w.updated)) : '');
  const cells = $derived(
    [
      (w?.now?.wind ?? w?.now?.gust) != null && 'weather_wind',
      (w?.hours?.some((h) => h.rain != null) || w?.now?.rain != null) && 'weather_rain',
      'weather_sun',
      (w?.now?.humidity ?? w?.now?.pressure ?? w?.now?.uv ?? w?.light) != null && 'weather_air',
    ].filter(Boolean),
  );
  const NAMES = { weather_wind: tr("Vent"), weather_rain: tr("Pluie sur 12 h"), weather_sun: tr("Soleil"), weather_air: tr("Air") };
</script>

<header>
  <button class="back" onclick={onback} aria-label={tr("Retour à l'accueil")}>‹</button>
  <h1>{tr("Météo")}</h1>
  {#if isAdmin()}<button class="gear" onclick={onsettings} aria-label={tr("Réglages de la météo")}><Icon name="sliders" size={22} /></button>{/if}
</header>

{#if !w}
  <p class="muted">{tr("Chargement…")}</p>
{:else if !w.ready}
  <section class="card start">
    <Icon name="cloud" size={40} />
    {#if !w.located}
      <h2>{tr("Où est la maison ?")}</h2>
      <p class="muted">{tr("Heim en a besoin pour demander la météo du bon endroit. Un kilomètre près suffit.")}</p>
      {#if isAdmin()}<button class="btn" onclick={onlocation}>{tr("Indiquer le lieu")}</button>{/if}
    {:else if !w.has_source}
      <h2>{tr("Aucune source de météo")}</h2>
      <p class="muted">{tr("Choisissez d'où viennent les prévisions, ou liez votre station.")}</p>
      {#if isAdmin()}<button class="btn" onclick={onsettings}>{tr("Choisir une source")}</button>{/if}
    {:else}
      <h2>{tr("En attente des prévisions…")}</h2>
      <p class="muted">{tr("Elles arrivent d'habitude en moins d'une minute, si la box a accès à Internet.")}</p>
    {/if}
  </section>
{:else}
  {#if some}<section class="card"><WeatherBlock kind="weather_alerts" page /></section>{/if}
  <section class="card"><WeatherBlock kind="weather_now" page /></section>
  {#if w.silent?.length}
    <p class="note"><Icon name="alert" size={17} /> {tr("La station ne répond plus pour une partie des mesures : Heim montre la prévision à la place.")}</p>
  {:else if w.measured?.length}
    <p class="note"><Icon name="sensor" size={17} /> {tr("Mesuré en direct par votre station, complété par la prévision.")}</p>
  {/if}
  {#if w.hours?.length}
    <h2>{tr("Heure par heure")}</h2>
    <section class="card hours"><WeatherBlock kind="weather_hours" page /></section>
  {/if}
  <div class="grid">
    {#each cells as k (k)}
      <div>
        <h2>{NAMES[k]}</h2>
        <section class="card cell"><WeatherBlock kind={k} w={2} h={2} /></section>
      </div>
    {/each}
  </div>
  {#if w.days?.length}
    <h2>{tr("Les prochains jours")} <small>{tr("rafales en {v}", { v: windUnit(w.units) })}</small></h2>
    <section class="card"><WeatherBlock kind="weather_days" page /></section>
  {/if}
  <footer>
    {#if w.old}<p class="old">{tr("Ces prévisions datent : la source ne répond plus.")}</p>{/if}
    {#if w.source}
      <p>{tr("Prévisions :")} {#if w.source.url}<a href={w.source.url} target="_blank" rel="noreferrer">{w.source.name}</a>{:else}{w.source.name}{/if}{w.source.licence ? ` (${w.source.licence})` : ''}{ago ? ` · ${tr("reçues à {h}", { h: ago })}` : ''}</p>
    {/if}
    {#if w.official?.source}
      <p>{tr("Alertes officielles :")} {#if w.official.source.url}<a href={w.official.source.url} target="_blank" rel="noreferrer">{w.official.source.name}</a>{:else}{w.official.source.name}{/if}</p>
    {/if}
  </footer>
{/if}

<style>
  header {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
  }

  h1 {
    flex: 1;
    margin: 0;
    font-size: 34px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  .back,
  .gear {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 50%;
    color: var(--muted);
  }

  .back {
    margin-left: -12px;
    font-size: 34px;
    line-height: 1;
    color: var(--ink);
  }

  h2 {
    margin: 18px 0 8px;
    font-size: 17px;
  }

  h2 small {
    font-weight: 400;
    font-size: 13px;
    color: var(--muted);
  }

  .card {
    border-radius: var(--radius-tile);
    background: var(--surface);
    box-shadow: var(--shadow);
    margin-bottom: 10px;
    overflow: hidden;
  }

  .hours {
    height: 168px;
  }

  .cell {
    height: 156px;
    margin: 0;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(156px, 1fr));
    gap: 0 10px;
  }

  .start {
    display: grid;
    justify-items: center;
    text-align: center;
    gap: 6px;
    padding: 34px 20px;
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

  .muted,
  footer {
    color: var(--muted);
  }

  .note {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 4px 10px;
    font-size: 14px;
    color: var(--muted);
  }

  footer {
    margin-top: 18px;
    font-size: 13px;
  }

  footer p {
    margin: 2px 0;
  }

  footer a {
    color: inherit;
  }

  .old {
    color: var(--alert);
    font-weight: 600;
  }
</style>

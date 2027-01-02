<script>
  // Réglages > Sources > Météo : prévisions, alertes officielles, station, alertes de Heim.
  import { onMount } from 'svelte';
  import { tr } from '../../lib/i18n.js';
  import { api, home, loadWeather, toast } from '../../lib/store.svelte.js';
  import { HEIM_ALERTS, MEASURES, SEVERITIES, WIND_UNITS, stationCandidates, thresholdShown, thresholdStored, windUnit } from '../../lib/weather.js';
  import Fold from '../Fold.svelte';
  import Icon from '../Icon.svelte';

  let { onnavigate } = $props();

  let s = $state(null);
  let c = $state(null);
  let busy = $state('');

  async function load() {
    try {
      s = await api('/weather/config');
      c ??= s.config;
    } catch (e) {
      toast(e.message, 'alert');
    }
  }
  onMount(() => {
    load();
    const t = setInterval(load, 8000);
    return () => clearInterval(t);
  });

  async function save() {
    try {
      c = (await api('/weather/config', { method: 'PUT', body: $state.snapshot(c) })).config;
      loadWeather();
    } catch (e) {
      toast(e.message, 'alert');
    }
  }

  /** Choisir une source : installée au besoin, puis mise en service. */
  async function choose(role, p) {
    const id = p?.id ?? '';
    busy = role + id;
    try {
      let need = false;
      if (p && !p.installed) {
        const r = await api('/plugins/install', { method: 'POST', body: { id } });
        need = (r.settings_schema ?? []).some((d) => d.required);
      }
      await api('/weather/source', { method: 'PUT', body: { role, id } });
      await load();
      loadWeather();
      if (need) {
        toast(tr("{v} est installé : il reste ses réglages", { v: p.name }));
        onnavigate(`integrations/plugin:${id}`);
      } else toast(p ? tr("Source : {v}", { v: p.name }) : tr("Aucune source"));
    } catch (e) {
      toast(e.message, 'alert');
      load();
    } finally {
      busy = '';
    }
  }

  const all = $derived(Object.values(home.entities));
  const stations = $derived(Object.fromEntries(MEASURES.map((m) => [m.id, stationCandidates(m.id, all)])));
  const linkable = $derived(MEASURES.filter((m) => stations[m.id].length || c?.station?.[m.id]));
  const linked = $derived(Object.keys(c?.station ?? {}).length);
  const u = $derived(c?.units ?? {});
  const UNIT = $derived({ gust: windUnit(u), frost: u.temp === 'f' ? '°F' : '°C', heat: u.temp === 'f' ? '°F' : '°C', rain: 'mm/h' });
  const WORDS = { gust: tr("à partir de"), frost: tr("à ou sous"), heat: tr("à partir de"), rain: tr("à partir de") };
  const ROLES = [
    { id: 'forecast', title: tr("Prévisions"), text: tr("Le temps des heures et des jours qui viennent.") },
    { id: 'alerts', title: tr("Alertes officielles"), text: tr("Celles du service météo de votre pays, avec leurs couleurs.") },
  ];
  const where = (e) => `${e.name}${e.room ? ` (${e.room})` : ''}`;
</script>

{#if s && c}
  {#if !s.located}
    <div class="warn">
      <span>{tr("Heim ne sait pas encore où est la maison.")}</span>
      <button class="btn" onclick={() => onnavigate('lieu')}>{tr("Indiquer le lieu")}</button>
    </div>
  {/if}

  {#each ROLES as r (r.id)}
    <h2>{r.title}</h2>
    <p class="muted small">{r.text}</p>
    <div class="choices" role="radiogroup" aria-label={r.title}>
      {#each s[r.id].choices as p (p.id)}
        {@const on = s[r.id].current === p.id}
        <div class="choice" class:on>
          <button role="radio" aria-checked={on} disabled={!!busy} onclick={() => !on && choose(r.id, p)}>
            <span class="dot" aria-hidden="true"></span>
            <span class="txt">
              <strong>{p.name}{#if busy === r.id + p.id} · {p.installed ? tr("un instant…") : tr("Installation…")}{/if}</strong>
              <span>{on && p.detail && p.status !== 'connected' ? p.detail : p.waiting ? tr("Installation en cours…") : p.description}</span>
            </span>
          </button>
          {#if p.installed}<button class="cog" onclick={() => onnavigate(`integrations/plugin:${p.id}`)} aria-label={tr("Réglages de {v}", { v: p.name })}><Icon name="sliders" size={19} /></button>{/if}
        </div>
      {/each}
      <div class="choice" class:on={!s[r.id].current}>
        <button role="radio" aria-checked={!s[r.id].current} disabled={!!busy} onclick={() => s[r.id].current && choose(r.id, null)}>
          <span class="dot" aria-hidden="true"></span>
          <span class="txt"><strong>{tr("Aucune")}</strong></span>
        </button>
      </div>
    </div>
  {/each}
  <p class="muted small">{tr("Votre service météo manque ? N'importe qui peut écrire son plugin : tout est expliqué dans le dépôt heim-plugins.")}</p>

  <h2>{tr("Station personnelle")}</h2>
  <p class="muted small">{tr("Liez les capteurs que vous avez dehors, un par un : une sonde Zigbee suffit. Ils passent avant la prévision pour le temps du moment, et la prévision prend le relais s'ils se taisent.")}</p>
  {#if linkable.length}
    <Fold title={tr("Capteurs liés")} sub={linked ? String(linked) : tr("aucun")} icon="sensor">
      {#each linkable as m (m.id)}
        <label class="field">
          <span>{m.name}{#if home.weather?.silent?.includes(m.id)} · <em>{tr("ne répond plus")}</em>{/if}</span>
          <select class="input" value={c.station[m.id] ?? ''} onchange={(e) => { c.station[m.id] = e.currentTarget.value; save(); }}>
            <option value="">{tr("Aucun (prévision)")}</option>
            {#each stations[m.id] as e (e.entity_id)}<option value={e.entity_id}>{where(e)}</option>{/each}
          </select>
        </label>
      {/each}
    </Fold>
  {:else}
    <p class="muted">{tr("Aucun capteur compatible pour l'instant.")}</p>
  {/if}

  <h2>{tr("Alertes de Heim")}</h2>
  <p class="muted small">{tr("Calculées ici, d'après la prévision et votre station : elles marchent dans tous les pays. Chacune est aussi un capteur pour vos automatismes (« Météo : Fortes rafales »).")}</p>
  {#each Object.entries(HEIM_ALERTS) as [k, a] (k)}
    <div class="opt">
      <label class="check"><input type="checkbox" bind:checked={c.watch[k].on} onchange={save} /> <strong>{a.title}</strong></label>
      {#if c.watch[k].on && c.watch[k].at != null}
        <label class="sub">
          {WORDS[k]}
          <input class="input num" type="number" step="any" value={thresholdShown(k, c.watch[k].at, u)} onchange={(e) => { const v = e.currentTarget.valueAsNumber; if (Number.isFinite(v)) { c.watch[k].at = thresholdStored(k, v, u); save(); } }} />
          {UNIT[k]}
        </label>
      {/if}
    </div>
  {/each}
  <label class="line">
    <span>{tr("Prévenir à l'avance")}</span>
    <select class="input" bind:value={c.ahead_h} onchange={save}>
      {#each [3, 6, 12, 18, 24] as h (h)}<option value={h}>{tr("{h} h avant", { h })}</option>{/each}
    </select>
  </label>
  <label class="line">
    <span>{tr("Alertes officielles à partir de")}</span>
    <select class="input" bind:value={c.official_from} onchange={save}>
      {#each Object.entries(SEVERITIES) as [id, name] (id)}<option value={id}>{name}</option>{/each}
    </select>
  </label>
  <label class="check row"><input type="checkbox" bind:checked={c.banner} onchange={save} /> {tr("Bandeau sur l'accueil")}</label>
  <label class="check row"><input type="checkbox" bind:checked={c.notify} onchange={save} /> {tr("Notification sur les téléphones, une fois par épisode")}</label>

  <h2>{tr("Affichage")}</h2>
  <label class="line">
    <span>{tr("Température")}</span>
    <select class="input" bind:value={c.units.temp} onchange={save}><option value="c">°C</option><option value="f">°F</option></select>
  </label>
  <label class="line">
    <span>{tr("Vent")}</span>
    <select class="input" bind:value={c.units.wind} onchange={save}>{#each Object.entries(WIND_UNITS) as [id, name] (id)}<option value={id}>{name}</option>{/each}</select>
  </label>
  <p class="muted small">{tr("Les capteurs météo de vos automatismes suivent ces unités : si vous en changez, revoyez leurs seuils.")}</p>
  <label class="check row"><input type="checkbox" bind:checked={c.shortcut} onchange={save} /> {tr("Raccourci météo en haut de l'accueil")}</label>
  <p><a class="btn quiet" href="#meteo">{tr("Voir la page météo")}</a></p>
{:else}
  <p class="muted">{tr("Chargement…")}</p>
{/if}

<style>
  h2 {
    margin-top: 26px !important;
    margin-bottom: 2px !important;
  }

  .small {
    font-size: 14px;
    margin: 0 0 10px;
  }

  .warn {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 14px;
    border-radius: 14px;
    background: color-mix(in srgb, var(--ember) 20%, var(--surface));
  }

  .choices {
    display: grid;
    gap: 8px;
  }

  .choice {
    display: flex;
    align-items: center;
    border-radius: 14px;
    border: 1.5px solid var(--line);
    background: var(--surface);
  }

  .choice.on {
    border-color: var(--ink);
  }

  .choice > button:first-child {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 50px;
    padding: 10px 14px;
    text-align: left;
  }

  .dot {
    flex: none;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    border: 2px solid var(--muted);
  }

  .on .dot {
    border: 6px solid var(--ink);
  }

  .txt {
    display: grid;
    line-height: 1.3;
  }

  .txt span {
    font-size: 14px;
    color: var(--muted);
  }

  .cog {
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    color: var(--muted);
  }

  .opt {
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .check.row {
    padding: 10px 0;
  }

  .check input {
    flex: none;
    width: 20px;
    height: 20px;
    accent-color: var(--ink);
  }

  .sub {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 8px 0 0 30px;
    color: var(--muted);
  }

  .sub .input {
    width: 92px;
  }

  .line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 0;
  }

  .line .input {
    width: auto;
    min-width: 130px;
  }

  em {
    font-style: normal;
    color: var(--alert);
  }

  a.btn {
    text-decoration: none;
  }
</style>

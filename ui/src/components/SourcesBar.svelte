<script>
  // En haut de l'accueil : les raccourcis vers les pages (météo…), et le bandeau des alertes.
  import { tr } from '../lib/i18n.js';
  import { home } from '../lib/store.svelte.js';
  import { bannerAlerts, conditionName, temp } from '../lib/weather.js';
  import Icon from './Icon.svelte';
  import { houseNow, power } from '../lib/usage.js';
  import SkyIcon from './weather/SkyIcon.svelte';

  const KEY = 'heim_alerts_closed';
  // Une alerte fermée le reste sur cet appareil, jusqu'à ce qu'elle change ou 24 h.
  function read() {
    try {
      const all = JSON.parse(localStorage.getItem(KEY) || '{}');
      return Object.fromEntries(Object.entries(all).filter(([, t]) => Date.now() - t < 86_400_000));
    } catch {
      return {};
    }
  }
  let closed = $state(read());
  const mark = (a) => `${a.id}:${a.tone}`;
  function close(a) {
    closed = { ...read(), [mark(a)]: Date.now() };
    try {
      localStorage.setItem(KEY, JSON.stringify(closed));
    } catch {
      /* navigation privée : fermée jusqu'au prochain chargement */
    }
  }

  const w = $derived(home.weather);
  const alerts = $derived(bannerAlerts(w, home.now).filter((a) => !(mark(a) in closed)));
  const sky = $derived(w?.shortcut && w.now?.temperature != null ? w.now : null);
  const house = $derived(home.usage?.shortcut ? houseNow(home.usage, home.entities).home : null);
</script>

{#each alerts.slice(0, 3) as a (a.id)}
  <div class="alert {a.tone}" role="status">
    <a href="#meteo">
      <Icon name={a.icon} size={24} />
      <span><strong>{a.title}</strong><span>{a.text}{a.source ? `${a.text ? ' · ' : ''}${a.source}` : ''}</span></span>
    </a>
    <button onclick={() => close(a)} aria-label={tr("Fermer cette alerte")}><Icon name="close" size={18} /></button>
  </div>
{/each}

{#if sky || house}
  <nav class="chips" aria-label={tr("Raccourcis")}>
    {#if sky}<a href="#meteo" aria-label={tr("Météo : {t}, {c}", { t: temp(sky.temperature, w.units), c: conditionName(sky.condition, sky.day) })}>
      <SkyIcon condition={sky.condition ?? w.days?.[0]?.condition} day={sky.day} size={26} />
      <strong class="num">{temp(sky.temperature, w.units)}</strong>
      <span>{conditionName(sky.condition, sky.day)}</span>
    </a>{/if}
    {#if house}<a href="#energie" aria-label={tr("Électricité : {v}", { v: power(house.v, house.unit) })}><Icon name="bolt" size={20} /><strong class="num">{power(house.v, house.unit)}</strong></a>{/if}
  </nav>
{/if}

<style>
  .alert {
    display: flex;
    align-items: center;
    margin-bottom: 10px;
    border-radius: var(--radius-tile);
    background: var(--tone);
    color: #fff;
  }

  .alert a {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 0 11px 16px;
    color: inherit;
    text-decoration: none;
  }

  .alert a > span {
    display: grid;
    line-height: 1.25;
  }

  .alert a span span {
    font-size: 14px;
  }

  .alert button {
    flex: none;
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
  }

  .yellow {
    --tone: #94700a;
  }

  .orange {
    --tone: #c2570a;
  }

  .red {
    --tone: #b3202d;
  }

  .blue {
    --tone: #2b6591;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 10px;
  }

  .chips a {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 42px;
    padding: 0 16px 0 10px;
    border-radius: var(--radius-chip);
    background: var(--surface);
    box-shadow: var(--shadow);
    color: inherit;
    text-decoration: none;
  }

  .chips span {
    color: var(--muted);
    font-size: 15px;
  }
</style>

<script>
  // Un bloc météo : le même dessin sur la page et en tuile sur l'accueil. Il s'adapte à la place
  // qu'on lui donne, et ce que la source ne donne pas n'apparaît pas.
  import { tr } from '../../lib/i18n.js';
  import { home } from '../../lib/store.svelte.js';
  import { nextSun } from '../../lib/housecards.js';
  import { HEIM_ALERTS, SEVERITIES, clockTime, conditionName, dayLabel, direction, heimAlert, hourLabel, officialAlert, rain, temp, tempValue, uvName, wind, windUnit, windValue } from '../../lib/weather.js';
  import Icon from '../Icon.svelte';
  import SkyIcon from './SkyIcon.svelte';

  /** page : sur la page météo, le bloc prend sa hauteur et montre tout. */
  let { kind, w = 4, h = 2, page = false } = $props();

  const data = $derived(home.weather);
  const now = $derived(data?.now ?? null);
  const u = $derived(data?.units ?? {});
  const today = $derived(data?.days?.[0] ?? null);
  const hours = $derived((data?.hours ?? []).slice(0, page ? 36 : 24));
  const days = $derived((data?.days ?? []).slice(0, page ? 7 : Math.max(1, Math.floor(h * 1.75))));
  const flat = $derived(!page && h === 1);
  const mini = $derived(!page && w === 1);

  // La courbe de température passe au-dessus des heures, chaque heure fait 52 px.
  const COL = 52;
  const curve = $derived.by(() => {
    const t = hours.map((x) => x.temperature);
    if (t.length < 2 || t.some((v) => v == null)) return null;
    const lo = Math.min(...t);
    const span = Math.max(4, Math.max(...t) - lo);
    const y = t.map((v) => 34 - ((v - lo) / span) * 26);
    return { y, line: y.map((v, i) => `${i ? 'L' : 'M'}${i * COL + COL / 2} ${v.toFixed(1)}`).join('') };
  });

  const week = $derived.by(() => {
    const lows = days.map((d) => d.min).filter((v) => v != null);
    const highs = days.map((d) => d.max).filter((v) => v != null);
    const lo = Math.min(...lows, ...highs);
    return { lo, span: Math.max(1, Math.max(...lows, ...highs) - lo) };
  });

  const next12 = $derived((data?.hours ?? []).slice(0, 12));
  const wet = $derived(next12.reduce((a, x) => a + (x.rain ?? 0), 0));
  const wettest = $derived(Math.max(2, ...next12.map((x) => x.rain ?? 0)));
  const nextWet = $derived(next12.find((x) => (x.rain ?? 0) >= 0.2 && (x.rain_chance ?? 100) >= 40));
  const rainText = $derived(
    (now?.rain ?? 0) >= 0.1 ? tr("Il pleut en ce moment") : nextWet ? tr("Vers {h}", { h: hourLabel(nextWet.time) }) : tr("Rien de prévu d'ici 12 h"),
  );

  const sun = $derived.by(() => {
    const d = home.sun?.days?.[0];
    const rise = today?.sunrise ?? (d ? Date.parse(d.rise) / 1000 : null);
    const set = today?.sunset ?? (d ? Date.parse(d.set) / 1000 : null);
    if (!rise || !set) return null;
    const p = Math.min(1, Math.max(0, (home.now / 1000 - rise) / (set - rise)));
    const a = Math.PI * (1 - p);
    return { rise, set, up: p > 0 && p < 1, x: 50 + 42 * Math.cos(a), y: 46 - 38 * Math.sin(a), next: nextSun(home.sun, home.now) };
  });

  const air = $derived(
    [
      now?.humidity != null && { name: tr("Humidité"), value: `${Math.round(now.humidity)} %` },
      now?.pressure != null && { name: tr("Pression"), value: `${Math.round(now.pressure)} hPa` },
      (now?.uv ?? today?.uv) != null && { name: now?.uv != null ? tr("UV") : tr("UV max"), value: `${Math.round(now?.uv ?? today.uv)} · ${uvName(now?.uv ?? today.uv)}` },
      data?.light != null && { name: tr("Luminosité"), value: `${Math.round(data.light)} lx` },
      page && now?.cloud != null && { name: tr("Nuages"), value: `${Math.round(now.cloud)} %` },
    ].filter(Boolean),
  );

  const alerts = $derived([
    ...(data?.official?.items ?? []).map((a) => ({ ...officialAlert(a, home.now), official: true })),
    ...(data?.alerts ?? []).map((a) => heimAlert(a, u, home.now)),
  ]);
  const extremes = $derived(today && (today.min != null || today.max != null) ? `${temp(today.min, u)} / ${temp(today.max, u)}` : '');
</script>

{#snippet none(text)}<p class="none">{text}</p>{/snippet}

{#if !data?.ready && !['weather_sun', 'weather_alerts'].includes(kind)}
  <div class="empty">
    <Icon name="cloud" size={22} />
    {#if !mini}<span>{data && !data.located ? tr("Météo : indiquez où est la maison") : data && !data.has_source ? tr("Météo : choisissez une source") : tr("En attente des prévisions…")}</span>{/if}
  </div>
{:else if kind === 'weather_now'}
  <div class="now" class:flat class:mini class:page>
    <SkyIcon condition={now?.condition ?? today?.condition} day={now?.day} size={page ? 92 : flat ? 42 : mini ? 30 : 62} />
    <div class="main">
      <strong class="big num">{temp(now?.temperature, u)}</strong>
      {#if !mini}<span>{conditionName(now?.condition ?? today?.condition, now?.day)}</span>{/if}
    </div>
    {#if w >= 3 || page}
      <dl class="side">
        {#if extremes}<div><dt>{tr("Min / max")}</dt><dd class="num">{extremes}</dd></div>{/if}
        {#if now?.feels_like != null && !flat}<div><dt>{tr("Ressenti")}</dt><dd class="num">{temp(now.feels_like, u)}</dd></div>{/if}
        {#if now?.gust != null && !flat}<div><dt>{tr("Rafales")}</dt><dd class="num">{wind(now.gust, u)}</dd></div>{/if}
      </dl>
    {/if}
  </div>
{:else if kind === 'weather_hours'}
  {#if !hours.length}{@render none(tr("Pas de prévision heure par heure."))}{:else}
    <div class="hours" data-noswipe>
      <div class="track" style:width="{hours.length * COL}px">
        {#each hours as x (x.time)}
          <div class="hour">
            <span class="t">{hourLabel(x.time)}</span>
            <SkyIcon condition={x.condition} day={x.day} size={flat ? 24 : 28} />
            {#if !flat && curve}<span class="room"></span>{/if}
            <strong class="num">{temp(x.temperature, u)}</strong>
            {#if !flat}<span class="chance num">{(x.rain_chance ?? 0) >= 20 ? `${Math.round(x.rain_chance)} %` : (x.rain ?? 0) >= 0.2 && x.rain_chance == null ? rain(x.rain) : ''}</span>{/if}
          </div>
        {/each}
        {#if !flat && curve}
          <svg class="curve" width={hours.length * COL} height="40" aria-hidden="true"><path d={curve.line} /></svg>
        {/if}
      </div>
    </div>
  {/if}
{:else if kind === 'weather_days'}
  {#if !days.length}{@render none(tr("Pas de prévision pour les jours suivants."))}{:else}
    <ul class="days" class:page>
      {#each days as d (d.date)}
        <li>
          <span class="d">{dayLabel(d.date, home.now)}</span>
          <SkyIcon condition={d.condition} size={30} />
          <span class="chance num">{(d.rain_chance ?? 0) >= 20 ? `${Math.round(d.rain_chance)} %` : ''}</span>
          <span class="num low">{temp(d.min, u)}</span>
          <span class="bar" aria-hidden="true">
            {#if d.min != null && d.max != null}<i style:left="{((d.min - week.lo) / week.span) * 100}%" style:right="{(1 - (d.max - week.lo) / week.span) * 100}%"></i>{/if}
          </span>
          <strong class="num">{temp(d.max, u)}</strong>
          {#if page}<span class="gust num">{#if d.gust != null}<Icon name="wind" size={14} />{Math.round(windValue(d.gust, u))}{/if}</span>{/if}
        </li>
      {/each}
    </ul>
  {/if}
{:else if kind === 'weather_wind'}
  <div class="cell" class:flat class:mini>
    <div class="dial">
      <svg viewBox="0 0 48 48" aria-hidden="true">
        <circle cx="24" cy="24" r="21" />
        <path class="tick" d="M24 3v4M45 24h-4M24 45v-4M3 24h4" />
        {#if now?.wind_dir != null}<path class="arrow" d="M24 37V12M17 30l7 7 7-7" style:transform="rotate({now.wind_dir}deg)" />{/if}
      </svg>
    </div>
    <div class="main">
      <strong class="num"><span class="big2">{now?.wind != null ? Math.round(windValue(now.wind, u)) : '–'}</span> {windUnit(u)}</strong>
      {#if !mini}
        <span>{now?.gust != null ? tr("Rafales {v}", { v: Math.round(windValue(now.gust, u)) }) : tr("Vent")}{now?.wind_dir != null ? ` · ${direction(now.wind_dir)}` : ''}</span>
      {/if}
    </div>
  </div>
{:else if kind === 'weather_temperature'}
  <div class="cell" class:flat class:mini>
    <span class="ic"><Icon name="thermo" size={flat ? 26 : 30} /></span>
    <div class="main">
      <strong class="num big2">{temp(now?.temperature, u)}</strong>
      {#if !mini}
        <span class="num">{extremes || tr("Dehors")}{now?.feels_like != null && !flat ? ` · ${tr("ressenti {v}", { v: temp(now.feels_like, u) })}` : ''}</span>
      {/if}
    </div>
  </div>
{:else if kind === 'weather_rain'}
  <div class="cell" class:flat class:mini>
    {#if flat || mini || !next12.length}
      <span class="ic water"><Icon name="drop" size={26} /></span>
    {:else}
      <div class="bars" aria-hidden="true">
        {#each next12 as x (x.time)}<i class:dry={!((x.rain ?? 0) >= 0.1)} style:height="{Math.max(6, ((x.rain ?? 0) / wettest) * 100)}%"></i>{/each}
      </div>
    {/if}
    <div class="main">
      <strong class="num big2">{rain(next12.length ? wet : now?.rain)}</strong>
      {#if !mini}<span>{rainText}</span>{/if}
    </div>
  </div>
{:else if kind === 'weather_sun'}
  {#if !sun}{@render none(tr("Réglez le lieu"))}{:else if flat || mini}
    <div class="cell flat" class:mini>
      <span class="ic"><Icon name={sun.up ? 'sun' : 'moon'} size={26} /></span>
      <div class="main"><strong class="num">{clockTime(sun.rise)}{mini ? '' : ` – ${clockTime(sun.set)}`}</strong>{#if !mini}<span>{tr("Lever et coucher")}</span>{/if}</div>
    </div>
  {:else}
    <div class="sunbox">
      <svg viewBox="0 0 100 52" aria-hidden="true">
        <path class="arc" d="M8 46A42 38 0 0 1 92 46" />
        <path class="ground" d="M2 46h96" />
        {#if sun.up}<circle class="sol" cx={sun.x} cy={sun.y} r="5" />{/if}
      </svg>
      <div class="ends">
        <span><small>{tr("Lever")}</small><strong class="num">{clockTime(sun.rise)}</strong></span>
        <span><small>{tr("Coucher")}</small><strong class="num">{clockTime(sun.set)}</strong></span>
      </div>
    </div>
  {/if}
{:else if kind === 'weather_air'}
  {#if !air.length}{@render none(tr("La source ne donne rien sur l'air."))}{:else}
    <dl class="air" class:flat class:page>
      {#each air.slice(0, flat ? Math.max(1, w - 1) : mini ? 2 : 5) as a (a.name)}<div><dt>{a.name}</dt><dd class="num">{a.value}</dd></div>{/each}
    </dl>
  {/if}
{:else if kind === 'weather_alerts'}
  {#if !alerts.length}
    <div class="calm"><Icon name="check" size={20} /> <span>{tr("Aucune alerte météo")}</span></div>
  {:else}
    <ul class="alerts" class:page>
      {#each alerts.slice(0, page ? 20 : Math.max(1, h * 2 - 1)) as a (a.id + a.text)}
        <li class={a.tone}>
          <span class="mark"><Icon name={a.icon ?? HEIM_ALERTS.gust.icon} size={19} /></span>
          <span class="txt">
            <strong>{a.title}{#if a.official} <em>{SEVERITIES[a.tone]}</em>{/if}</strong>
            <span>{a.text}</span>
            {#if page && a.more}<span>{a.more}</span>{/if}
          </span>
        </li>
      {/each}
    </ul>
  {/if}
{/if}

<style>
  .empty,
  .calm,
  .none {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 100%;
    margin: 0;
    padding: 0 14px;
    color: var(--muted);
  }

  .main {
    display: grid;
    min-width: 0;
    line-height: 1.2;
  }

  .main > span {
    color: var(--muted);
    font-size: 14px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .big {
    font-size: 40px;
    line-height: 1;
    letter-spacing: -0.03em;
    font-weight: 600;
  }

  .big2 {
    font-size: 30px;
    line-height: 1.05;
    letter-spacing: -0.02em;
    font-weight: 600;
  }

  .now {
    display: flex;
    align-items: center;
    gap: 14px;
    height: 100%;
    padding: 0 16px;
  }

  .now.mini {
    flex-direction: column;
    justify-content: center;
    gap: 2px;
    padding: 0;
  }

  .flat .big,
  .flat .big2 {
    font-size: 24px;
  }

  .mini .big,
  .mini .big2 {
    font-size: 19px;
  }

  .now.page {
    padding: 14px 18px;
  }

  .now.page .big {
    font-size: 64px;
  }

  .now.page .main > span {
    font-size: 18px;
    margin-top: 4px;
  }

  dl {
    margin: 0;
  }

  dt {
    color: var(--muted);
    font-size: 13px;
  }

  dd {
    margin: 0;
    font-weight: 600;
    white-space: nowrap;
  }

  .side {
    display: grid;
    gap: 4px;
    margin-left: auto;
    text-align: right;
    line-height: 1.25;
  }

  .hours {
    height: 100%;
    overflow-x: auto;
    scrollbar-width: none;
    padding: 0 6px;
  }

  .track {
    position: relative;
    display: flex;
    height: 100%;
    align-items: center;
  }

  .hour {
    flex: none;
    width: 52px;
    display: grid;
    justify-items: center;
    gap: 2px;
    line-height: 1.2;
  }

  .hour .t {
    font-size: 13px;
    color: var(--muted);
  }

  .hour .room {
    height: 40px;
  }

  .chance {
    min-height: 16px;
    font-size: 12px;
    font-weight: 600;
    color: var(--focus);
  }

  .curve {
    position: absolute;
    left: 0;
    top: 50%;
    margin-top: -22px;
    pointer-events: none;
  }

  .curve path {
    fill: none;
    stroke: var(--ink);
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
    opacity: 0.75;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .days {
    height: 100%;
    display: grid;
    align-content: space-evenly;
    padding: 6px 16px;
  }

  .days li {
    display: grid;
    grid-template-columns: minmax(74px, 1.3fr) 30px 40px 34px minmax(40px, 2fr) 34px;
    align-items: center;
    gap: 6px;
  }

  .days.page {
    gap: 10px;
    padding: 12px 16px;
  }

  .days.page li {
    grid-template-columns: minmax(76px, 1fr) 30px 36px 32px minmax(30px, 2fr) 32px 42px;
  }

  .days .d {
    white-space: nowrap;
    font-weight: 600;
    font-size: 15px;
  }

  .days .low,
  .days .gust {
    color: var(--muted);
    text-align: right;
  }

  .days .gust {
    display: inline-flex;
    align-items: center;
    justify-content: flex-end;
    gap: 3px;
    font-size: 13px;
  }

  .bar {
    position: relative;
    height: 5px;
    border-radius: 3px;
    background: var(--surface-2);
  }

  .bar i {
    position: absolute;
    top: 0;
    bottom: 0;
    min-width: 5px;
    border-radius: 3px;
    background: var(--ink);
    opacity: 0.55;
  }

  .cell {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    height: 100%;
    gap: 8px;
    padding: 14px 16px;
  }

  .cell.flat {
    flex-direction: row;
    justify-content: flex-start;
    align-items: center;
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

  .mini strong {
    font-size: 14px;
  }

  .ic {
    color: var(--muted);
  }

  .ic.water {
    color: var(--focus);
  }

  .dial svg {
    display: block;
    width: 58px;
    height: 58px;
    fill: none;
    stroke: var(--line);
    stroke-width: 2;
  }

  .flat .dial svg {
    width: 42px;
    height: 42px;
  }

  .mini .dial svg {
    width: 30px;
    height: 30px;
  }

  .dial .tick {
    stroke: var(--muted);
  }

  .dial .arrow {
    stroke: var(--focus);
    stroke-width: 3.4;
    stroke-linecap: round;
    stroke-linejoin: round;
    transform-origin: 24px 24px;
    transition: transform 0.6s ease;
  }

  .bars {
    display: flex;
    align-items: flex-end;
    gap: 3px;
    height: 46px;
  }

  .bars i {
    flex: 1;
    border-radius: 2px;
    background: var(--focus);
  }

  .bars i.dry {
    background: var(--surface-2);
  }

  .sunbox {
    display: grid;
    align-content: space-between;
    height: 100%;
    padding: 12px 16px;
  }

  .sunbox svg {
    width: 100%;
    max-height: 78px;
    overflow: visible;
  }

  .arc,
  .ground {
    fill: none;
    stroke: var(--line);
    stroke-width: 2;
  }

  .arc {
    stroke-dasharray: 3 4;
    stroke: var(--muted);
  }

  .sol {
    fill: #f5b32f;
  }

  .ends {
    display: flex;
    justify-content: space-between;
  }

  .ends span {
    display: grid;
    line-height: 1.2;
  }

  .ends span:last-child {
    text-align: right;
  }

  .ends small {
    color: var(--muted);
  }

  .air {
    display: grid;
    align-content: space-evenly;
    height: 100%;
    padding: 10px 16px;
  }

  .air div {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 8px;
  }

  .air dd {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .air.flat {
    grid-auto-flow: column;
    align-content: center;
  }

  .air.flat div {
    display: grid;
    line-height: 1.2;
  }

  .air.page {
    gap: 10px;
    padding: 14px 16px;
  }

  .alerts {
    display: grid;
    align-content: center;
    gap: 6px;
    height: 100%;
    padding: 6px 12px;
  }

  .alerts.page {
    gap: 10px;
    padding: 12px;
  }

  .alerts li {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .mark {
    flex: none;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: 12px;
    background: var(--tone);
    color: #fff;
  }

  .yellow {
    --tone: #b98a00;
  }

  .orange {
    --tone: #d9660a;
  }

  .red {
    --tone: #c62f3b;
  }

  .blue {
    --tone: #2f6f9f;
  }

  .txt {
    display: grid;
    line-height: 1.25;
    min-width: 0;
  }

  .txt > span {
    font-size: 14px;
    color: var(--muted);
  }

  .txt em {
    margin-left: 6px;
    font-style: normal;
    font-size: 12px;
    padding: 1px 7px;
    border-radius: 8px;
    background: var(--tone);
    color: #fff;
  }
</style>

<script>
  // Réglages > Sources > Électricité (et Eau, fioul et gaz) : la liste de ce qu'on a, et « + Ajouter ».
  import { onMount } from 'svelte';
  import { tr } from '../../lib/i18n.js';
  import { api, home, loadUsage, toast } from '../../lib/store.svelte.js';
  import { KINDS, blankLine, kindsOf, topicOf } from '../../lib/usage.js';
  import Icon from '../Icon.svelte';
  import Sheet from '../Sheet.svelte';
  import LineSheet from './LineSheet.svelte';

  let { topic } = $props();

  let c = $state(null);
  let found = $state([]);
  let sheet = $state(null);

  onMount(async () => {
    try {
      const r = await api('/usage/config');
      c = r.config;
      found = r.found;
    } catch (e) {
      toast(e.message, 'alert');
    }
  });

  async function save(next, done = tr("Enregistré")) {
    try {
      const r = await api('/usage/config', { method: 'PUT', body: next });
      c = r.config;
      found = r.found;
      sheet = null;
      toast(done);
      loadUsage();
    } catch (e) {
      toast(e.message, 'alert');
    }
  }

  const copy = () => $state.snapshot(c);
  function put(line, at) {
    const n = copy();
    if (at == null) n.lines.push(line);
    else n.lines[at] = line;
    return save(n);
  }
  function remove(at) {
    const n = copy();
    n.lines.splice(at, 1);
    return save(n, tr("Supprimé"));
  }
  function ignore(f) {
    const n = copy();
    n.ignored = [...(n.ignored ?? []), f.device];
    return save(n, tr("Il ne sera plus proposé"));
  }

  const mine = $derived((c?.lines ?? []).map((l, at) => ({ l, at })).filter((x) => topicOf(x.l.kind) === topic));
  const offers = $derived(found.filter((f) => topicOf(f.line.kind) === topic));
  const name = (id) => home.entities[id]?.name ?? tr("capteur introuvable");
  const sensors = (l) => [l.level && name(l.level), ...(l.index ?? []).slice(0, 1).map((i) => name(i.entity)), l.power && name(l.power)].filter(Boolean).join(', ');
  const INTRO = {
    energy: tr("Ajoutez votre compteur, et si vous en avez, vos panneaux, votre batterie et les prises à suivre."),
    fluids: tr("Ajoutez ce que vous avez : une ligne par compteur et par cuve, autant que vous voulez."),
  };
</script>

{#if c}
  <p class="muted">{INTRO[topic]}</p>

  {#each offers as f (f.device)}
    <section class="found">
      <Icon name="bolt" size={26} />
      <div>
        <strong>{tr("{v} trouvé", { v: KINDS[f.line.kind].name })}</strong>
        <span>{f.name === f.model ? f.model : `${f.name} (${f.model})`}{f.line.index.length > 1 ? ` · ${f.line.index.map((i) => i.label).join(', ')}` : ''}</span>
      </div>
      <div class="do">
        <button class="btn" onclick={() => put(f.line)}>{tr("L'utiliser")}</button>
        <button class="btn quiet" onclick={() => ignore(f)}>{tr("Non")}</button>
      </div>
    </section>
  {/each}

  <ul>
    {#each mine as { l, at } (l.id)}
      <li>
        <button onclick={() => (sheet = { line: l, at })}>
          <span class="ic"><Icon name={KINDS[l.kind].icon} size={20} /></span>
          <span class="txt"><strong>{l.name}</strong><span>{sensors(l)}</span></span>
          <span class="chev" aria-hidden="true">›</span>
        </button>
      </li>
    {/each}
  </ul>
  <button class="btn quiet add" onclick={() => (sheet = { pick: true })}><Icon name="plus" size={18} /> {tr("Ajouter")}</button>

  {#if mine.length}
    <label class="row">
      <span>{tr("Monnaie")}</span>
      <input class="input" maxlength="4" value={c.currency} onchange={(e) => save({ ...copy(), currency: e.currentTarget.value })} />
    </label>
    {#if topic === 'energy'}
      <label class="check"><input type="checkbox" checked={c.shortcut} onchange={(e) => save({ ...copy(), shortcut: e.currentTarget.checked })} /> {tr("Raccourci en haut de l'accueil")}</label>
    {/if}
    <p><a class="btn quiet" href={topic === 'energy' ? '#energie' : '#eau'}>{tr("Voir la page")}</a></p>
  {/if}
{:else}
  <p class="muted">{tr("Chargement…")}</p>
{/if}

{#if sheet?.pick}
  <Sheet title={tr("C'est quoi ?")} onclose={() => (sheet = null)}>
    <ul>
      {#each kindsOf(topic) as k (k.id)}
        <li>
          <button onclick={() => (sheet = { line: blankLine(k.id), at: null })}>
            <span class="ic"><Icon name={k.icon} size={20} /></span>
            <span class="txt"><strong>{k.name}</strong><span>{k.hint}</span></span>
            <span class="chev" aria-hidden="true">›</span>
          </button>
        </li>
      {/each}
    </ul>
  </Sheet>
{:else if sheet?.line}
  {#key sheet}
    <LineSheet line={sheet.line} currency={c.currency} onsave={(l) => put(l, sheet.at)} ondelete={sheet.at == null ? null : () => remove(sheet.at)} onclose={() => (sheet = null)} />
  {/key}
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
    min-width: 0;
    display: grid;
  }

  .txt span {
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: 14px;
    color: var(--muted);
  }

  .chev {
    font-size: 22px;
    color: var(--muted);
  }

  .add {
    margin: 14px 0;
  }

  .found {
    display: grid;
    grid-template-columns: auto 1fr;
    align-items: center;
    gap: 10px 14px;
    padding: 16px;
    margin-bottom: 12px;
    border-radius: var(--radius-tile);
    background: var(--surface);
    border: 1.5px solid var(--ink);
  }

  .found > div:not(.do) {
    display: grid;
    line-height: 1.3;
  }

  .found span {
    font-size: 14px;
    color: var(--muted);
  }

  .do {
    grid-column: 1 / -1;
    display: flex;
    gap: 8px;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 0;
  }

  .row .input {
    width: 84px;
    text-align: center;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 0;
  }

  .check input {
    width: 20px;
    height: 20px;
    accent-color: var(--ink);
  }

  a.btn {
    text-decoration: none;
  }
</style>

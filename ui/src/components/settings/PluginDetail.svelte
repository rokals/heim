<script>
  import { tr, locale } from '../../lib/i18n.js';
  // Un plugin externe : sa page, ses réglages (formulaire tiré de son manifeste), son état,
  // mise à jour, journal, et la zone dangereuse.
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../Icon.svelte';
  import PluginPage from './PluginPage.svelte';
  import { api, toast } from '../../lib/store.svelte.js';

  let { id, onremoved = null } = $props();

  let p = $state(null);
  let form = $state({});
  let log = $state([]);
  let busy = $state(false);
  let timer;

  async function load(first = false) {
    const all = await api('/plugins').catch(() => null);
    const found = all?.installed?.find((x) => x.id === id);
    if (found) {
      p = found;
      if (first) form = { ...found.settings };
    }
    log = (await api(`/plugins/${id}/log`).catch(() => ({ lines: [] }))).lines;
  }
  onMount(() => {
    load(true);
    timer = setInterval(load, 4000);
  });
  onDestroy(() => clearInterval(timer));

  async function save(e) {
    e.preventDefault();
    busy = true;
    try {
      p = await api(`/plugins/${id}`, { method: 'PUT', body: { settings: $state.snapshot(form), enabled: true } });
      toast(tr("Réglages enregistrés, le plugin redémarre"));
    } catch (err) {
      toast(err.message, 'alert');
    } finally {
      busy = false;
    }
  }

  async function restart() {
    await api(`/plugins/${id}/restart`, { method: 'POST' }).catch((e) => toast(e.message, 'alert'));
    toast(tr("Plugin relancé"));
  }

  async function upgrade() {
    busy = true;
    updating = true;
    try {
      p = await api(`/plugins/${id}/update`, { method: 'POST' });
      toast(tr("{v} mis à jour", { v: p.name }));
    } catch (e) {
      toast(e.message, 'alert');
    } finally {
      busy = false;
      updating = false;
      load();
    }
  }
  let updating = $state(false);

  // Deux façons de partir. Celle qui efface tout se confirme.
  let sure = $state(false);
  async function remove(erase) {
    if (erase && !sure) {
      sure = true;
      return;
    }
    busy = true;
    try {
      await api(`/plugins/${id}?erase=${erase}`, { method: 'DELETE' });
      toast(erase ? tr("Plugin et données supprimés") : tr("Plugin supprimé : ses appareils reviendront si vous le réinstallez"));
      onremoved?.();
    } catch (e) {
      toast(e.message, 'alert');
    } finally {
      busy = false;
    }
  }

  const mo = (b) => tr("{v} Mo", { v: Math.round(b / 1048576) });
  const since = (iso) => new Date(iso).toLocaleString(locale(), { hour: '2-digit', minute: '2-digit', day: 'numeric', month: 'short' });
</script>

{#if p}
  {#if p.waiting}
    <p><strong>{tr("Installation en cours…")}</strong></p>
    <p class="muted">{p.trouble ? tr("Pas encore : {v}. Heim réessaie tout seul.", { v: p.trouble }) : tr("Heim télécharge le plugin. Vos appareils et vos réglages sont gardés.")}</p>
  {:else if p.native && p.enabled}
    <PluginPage {id} />
  {:else if !p.enabled}
    <p class="muted">{tr("Plugin éteint : allumez-le pour voir sa page.")}</p>
  {/if}

  {#if p.update}
    <div class="update">
      <span><strong>{tr("Version {v} disponible", { v: p.update })}</strong><small class="muted">{tr("Installée : {v}", { v: p.version ?? '–' })}</small></span>
      <button class="btn" onclick={upgrade} disabled={busy}>{updating ? tr("Mise à jour…") : tr("Mettre à jour")}</button>
    </div>
  {/if}

  <h3>{tr("À propos du plugin")}</h3>
  <dl class="facts">
    <div><dt>{tr("Version")}</dt><dd>{p.version ?? '–'}</dd></div>
    <div><dt>{tr("Auteur")}</dt><dd>{p.author ?? '–'}{p.official ? '' : ` · ${tr("communauté")}`}</dd></div>
    <div><dt>{tr("Mémoire")}</dt><dd class="num">{p.usage?.memory ? mo(p.usage.memory) : '–'}{p.memory_mb != null ? ` (${tr("annoncé : {v} Mo", { v: Math.round(p.memory_mb) })})` : ''}</dd></div>
    <div><dt>{tr("Processeur")}</dt><dd class="num">{p.usage?.cpu != null ? `${p.usage.cpu} %` : '–'}</dd></div>
    <div><dt>{tr("Démarré")}</dt><dd>{p.run?.running && p.run.started_at ? since(p.run.started_at) : tr("arrêté")}</dd></div>
    {#if p.run?.restarts}<div><dt>{tr("Redémarrages")}</dt><dd class="num">{p.run.restarts}</dd></div>{/if}
  </dl>

  {#if p.settings_schema?.length}
    <h3>{tr("Réglages")}</h3>
    <form onsubmit={save}>
      {#each p.settings_schema as d (d.key)}
        {#if d.type === 'boolean'}
          <label class="check"><input type="checkbox" bind:checked={form[d.key]} /> {d.label || d.key}</label>
        {:else}
          <label class="field">
            <span>{d.label || d.key}{d.required ? ' *' : ''}</span>
            {#if d.type === 'select'}
              <select class="input" bind:value={form[d.key]}>
                {#each d.options as o (String(o))}<option value={o}>{o}</option>{/each}
              </select>
            {:else}
              <input class="input" type={d.type === 'password' ? 'password' : d.type === 'number' ? 'number' : 'text'} step="any" bind:value={form[d.key]} placeholder={d.default != null ? String(d.default) : ''} autocomplete="off" />
            {/if}
            {#if d.help}<small class="muted">{d.help}</small>{/if}
          </label>
        {/if}
      {/each}
      <button class="btn" type="submit" disabled={busy}>{tr("Enregistrer et démarrer")}</button>
    </form>
  {/if}

  <div class="actions">
    <button class="btn quiet" onclick={restart} disabled={busy || !p.enabled}><Icon name="restart" size={18} /> {tr("Relancer")}</button>
  </div>

  <details open={p.run?.last_exit && !p.run?.running}>
    <summary>{tr("Journal du plugin")}</summary>
    {#if log.length}<pre>{log.join('\n')}</pre>{:else}<p class="muted">{tr("Rien pour l'instant.")}</p>{/if}
  </details>

  <section class="zone">
    <h3><Icon name="alert" size={20} /> {tr("Zone dangereuse")}</h3>
    <div class="choice">
      <p><strong>{tr("Supprimer le plugin, garder mes appareils")}</strong><span>{tr("Ses appareils disparaissent de Heim, mais leurs noms, pièces, clés et réglages sont mis de côté : réinstallez-le un jour, et tout revient.")}</span></p>
      <button class="btn quiet red" onclick={() => remove(false)} disabled={busy}>{tr("Supprimer le plugin")}</button>
    </div>
    <div class="choice">
      <p><strong>{tr("Tout supprimer")}</strong><span>{tr("Le plugin, ses appareils, leurs clés, ses comptes et ses réglages. Irréversible : pour le reprendre, tout sera à refaire.")}</span></p>
      <button class="btn red full" onclick={() => remove(true)} disabled={busy}>{sure ? tr("Oui, tout supprimer pour de bon") : tr("Tout supprimer")}</button>
      {#if sure}<button class="btn quiet" onclick={() => (sure = false)} disabled={busy}>{tr("Annuler")}</button>{/if}
    </div>
  </section>
{:else}
  <p class="muted">{tr("Chargement…")}</p>
{/if}

<style>
  .facts {
    display: grid;
    gap: 8px;
    margin: 8px 0 16px;
  }

  .facts div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }

  dt {
    color: var(--muted);
  }

  dd {
    margin: 0;
    text-align: right;
  }

  h3 {
    margin: 28px 0 8px;
    font-size: 16px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 8px 0;
  }

  .check input {
    width: 20px;
    height: 20px;
    accent-color: var(--ink);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 16px 0;
  }

  .update {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    margin: 20px 0;
    padding: 14px;
    border-radius: 16px;
    background: color-mix(in srgb, var(--moss) 14%, var(--surface));
  }

  .update span {
    display: grid;
  }

  .zone {
    margin-top: 32px;
    padding: 4px 16px 16px;
    border: 2px solid var(--alert);
    border-radius: 18px;
    background: color-mix(in srgb, var(--alert) 7%, var(--surface));
  }

  .zone h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 12px 0 4px;
    font-size: 18px;
    color: var(--alert);
  }

  .choice {
    padding: 12px 0;
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }

  .choice + .choice {
    border-top: 1px solid color-mix(in srgb, var(--alert) 35%, transparent);
    padding-bottom: 0;
  }

  .choice p {
    flex: 1 1 100%;
    display: grid;
    gap: 2px;
    margin: 0;
  }

  .choice span {
    font-size: 14px;
    color: var(--muted);
  }

  .red {
    color: var(--alert);
  }

  .red.full {
    background: var(--alert);
    color: #fff;
  }

  summary {
    cursor: pointer;
    color: var(--muted);
    font-weight: 600;
  }

  pre {
    max-height: 260px;
    overflow: auto;
    padding: 10px;
    border-radius: 12px;
    background: var(--surface-2);
    font-size: 11px;
    white-space: pre-wrap;
    word-break: break-word;
  }
</style>

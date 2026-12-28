<script>
  // La page d'un plugin, ou (avec `device`) ce qu'il ajoute à la fiche d'un appareil. Relue
  // quand le plugin dit qu'elle a changé.
  import { onDestroy, untrack } from 'svelte';
  import { tr } from '../../lib/i18n.js';
  import { api, home, toast } from '../../lib/store.svelte.js';
  import PluginBlocks from './PluginBlocks.svelte';

  let { id, device = null } = $props();

  let page = $state(null);
  let error = $state('');
  let busy = $state(null);
  // Une page donnée en réponse à un bouton (diagnostic) reste, le temps qu'on s'en serve.
  let pinned = false;
  let timer;

  async function load() {
    if (pinned) return;
    clearTimeout(timer);
    try {
      page = await api(`/plugins/${id}/page${device ? `?device=${encodeURIComponent(device)}` : ''}`);
      error = '';
      if (page.refresh) timer = setTimeout(load, page.refresh * 1000);
    } catch (e) {
      error = e.message;
      timer = setTimeout(load, 5000);
    }
  }

  // Au plus une lecture par seconde, même si le plugin est bavard.
  let soon;
  $effect(() => {
    void home.plugins[id];
    void JSON.stringify(home.integrations[id] ?? null);
    untrack(() => {
      clearTimeout(soon);
      if (!page) load();
      else soon = setTimeout(load, 700);
    });
  });
  onDestroy(() => {
    clearTimeout(timer);
    clearTimeout(soon);
  });

  async function act(button, params = {}) {
    if (busy || (button.confirm && !confirm(button.confirm))) return false;
    busy = button.action + JSON.stringify(button.params ?? {});
    try {
      const r = await api(`/plugins/${id}/action`, { method: 'POST', body: { action: button.action, params: { ...button.params, ...params }, device } });
      if (r?.toast) toast(r.toast);
      pinned = Boolean(r?.page);
      if (r?.page) page = r.page;
      else await load();
      return true;
    } catch (e) {
      toast(e.message, 'alert');
      return false;
    } finally {
      busy = null;
    }
  }
</script>

{#if page}
  <PluginBlocks blocks={page.blocks} {act} {busy} />
{:else if error}
  <p class="muted">{error}</p>
{:else}
  <p class="muted">{tr("Chargement…")}</p>
{/if}

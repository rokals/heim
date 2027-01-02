<script>
  // L'en-tête des pages toutes faites : retour à l'accueil, titre, réglages pour l'admin.
  import { tr } from '../lib/i18n.js';
  import { isAdmin } from '../lib/store.svelte.js';
  import Icon from './Icon.svelte';

  let { title, onback, onsettings, label } = $props();
</script>

<header>
  <button class="back" onclick={onback} aria-label={tr("Retour à l'accueil")}>‹</button>
  <h1>{title}</h1>
  {#if isAdmin()}<button class="gear" onclick={onsettings} aria-label={label}><Icon name="sliders" size={22} /></button>{/if}
</header>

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
    line-height: 1.1;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  .back,
  .gear {
    display: grid;
    place-items: center;
    flex: none;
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
</style>

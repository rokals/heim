<script>
  import { tr } from '../../lib/i18n.js';
  // Tuya en local : importer le fichier de tinytuya, ou ajouter un appareil à la main.
  import { onMount } from 'svelte';
  import Icon from '../Icon.svelte';
  import { api, home, toast } from '../../lib/store.svelte.js';
  import { ago } from '../../lib/house.js';

  let { embedded = false } = $props();

  let cfg = $state(null);
  let found = $state(null);
  let scanning = $state(false);
  let editing = $state(null);
  let adding = $state(false);
  let blank = () => ({ id: '', name: '', key: '', ip: '', version: '', category: 'cz' });
  let draft = $state(blank());

  async function load() {
    cfg = await api('/tuya').catch(() => cfg);
    cloud = await api('/tuya/cloud').catch(() => cloud);
    // Le code est gardé par Heim : le même sur tous les écrans (sans écraser une saisie).
    if (cloud?.user_code && !codeTouched) userCode = cloud.user_code;
  }

  // Le compte Smart Life relié : Heim y lit les nouveaux appareils tout seul.
  let cloud = $state(null);
  let syncing = $state(false);
  let leaving = $state(false);
  let codeTouched = false;

  onMount(() => {
    const t = setInterval(load, 20000);
    return () => clearInterval(t);
  });

  const status = $derived(home.integrations.tuya);

  // Un appareil arrivé tout seul relance Tuya : la liste suit.
  $effect(() => {
    void JSON.stringify(home.integrations.tuya);
    load();
  });

  async function sync(back = null) {
    syncing = true;
    try {
      const r = await api('/tuya/cloud/sync', { method: 'POST', body: back ? { restore_id: back.id } : {} });
      cfg = r;
      if (back) toast(r.added ? tr("« {name} » est de retour dans Heim", { name: back.name || back.id }) : tr("« {name} » n'est plus dans Smart Life", { name: back.name || back.id }));
      else {
        qrResult = r;
        toast(r.added ? tr("{added} appareil(s) ajouté(s)", { added: r.added }) : r.removed ? tr("Rien de nouveau, mais {n} appareil(s) retiré(s) de Heim : touchez « Remettre »", { n: r.removed }) : tr("Rien de nouveau dans Smart Life"));
      }
    } catch (e) {
      toast(e.message, 'alert');
    }
    syncing = false;
    load();
  }

  async function leave() {
    if (!confirm(tr("Déconnecter le compte Smart Life ? Vos appareils restent dans Heim, mais les nouveaux n'arriveront plus tout seuls."))) return;
    leaving = true;
    try {
      const r = await api('/tuya/cloud', { method: 'DELETE' });
      qrResult = null;
      toast(r.revoked ? tr("Compte Smart Life déconnecté") : tr("Compte oublié par Heim. Vous pouvez aussi retirer l'autorisation dans Smart Life."));
    } catch (e) {
      toast(e.message, 'alert');
    }
    leaving = false;
    load();
  }

  function deviceState(d) {
    const e = d.entities.map((id) => home.entities[id]).find(Boolean);
    if (!d.supported) return { text: tr("non pris en charge en local (caméra, sonnette ou appareil sur pile)"), bad: true };
    if (!e?.state) return { text: d.ip ? tr("connexion…") : tr("recherche sur le réseau… (ou indiquez l'adresse IP)") };
    return e.state.available ? { text: tr("connecté"), ok: true } : { text: tr("injoignable"), bad: true };
  }

  // `change` reçoit la liste du moment : un appareil arrivé tout seul entre-temps ne se perd pas.
  async function save(change, enabled = cfg.enabled) {
    try {
      const devices = change((await api('/tuya')).devices);
      cfg = await api('/tuya', {
        method: 'PUT',
        body: {
          enabled,
          devices: devices.map((d) => ({ id: d.id, name: d.name, key: d.key || null, ip: d.ip || null, version: d.version || null, category: d.category || null })),
        },
      });
      toast(tr("Tuya enregistré"));
      return true;
    } catch (e) {
      toast(e.message, 'alert');
      return false;
    }
  }

  async function importFile(e) {
    const input = e.currentTarget;
    const file = input.files?.[0];
    if (!file) return;
    const text = await file.text();
    try {
      const r = await fetch('/api/tuya/import', { method: 'POST', body: text, headers: { 'content-type': 'text/plain' } });
      const data = await r.json();
      if (!r.ok) throw new Error(data.error);
      cfg = data;
      toast(data.added ? tr("{added} appareil(s) ajouté(s)", { added: data.added }) : tr("Appareils mis à jour"));
    } catch (err) {
      toast(err.message, 'alert');
    }
    input.value = '';
  }

  async function scan() {
    scanning = true;
    found = await api('/tuya/scan', { method: 'POST' }).catch(() => []);
    scanning = false;
  }

  async function saveEdit(e) {
    e.preventDefault();
    const edited = editing;
    if (await save((list) => list.map((d) => (d.id === edited.id ? edited : d)))) editing = null;
  }

  async function addManual(e) {
    e.preventDefault();
    if (await save((list) => [...list, draft], true)) {
      adding = false;
      draft = blank();
    }
  }

  async function remove(d) {
    if (!confirm(tr("Retirer « {name} » de Heim ?", { name: d.name }))) return;
    await save((list) => list.filter((x) => x.id !== d.id));
  }

  const known = (id) => cfg?.devices.some((d) => d.id === id);

  // Connexion Smart Life : un QR code à scanner dans l'appli, et les clés arrivent toutes seules.
  let userCode = $state('');
  try {
    userCode = localStorage.getItem('heim_tuya_usercode') || '';
  } catch {}
  let qr = $state(null);
  let qrBusy = $state(false);
  let qrResult = $state(null);
  let pollTimer = null;

  async function startQr(e) {
    e?.preventDefault();
    qrBusy = true;
    qrResult = null;
    try {
      try {
        localStorage.setItem('heim_tuya_usercode', userCode.trim());
      } catch {}
      qr = await api('/tuya/cloud/qr', { method: 'POST', body: { user_code: userCode.trim() } });
      poll(Date.now());
    } catch (err) {
      toast(err.message, 'alert');
    }
    qrBusy = false;
  }

  function poll(started) {
    clearTimeout(pollTimer);
    pollTimer = setTimeout(async () => {
      if (!qr) return;
      if (Date.now() - started > 3 * 60 * 1000) {
        qr = null;
        toast(tr("QR code expiré : recommencez"), 'alert');
        return;
      }
      try {
        const r = await api('/tuya/cloud/poll', { method: 'POST', body: { user_code: userCode.trim(), qrcode: qr.qrcode } });
        if (r.pending) return poll(started);
        qr = null;
        qrResult = r;
        if (r.devices) cfg = r;
        toast(tr("{n} appareil(s) Tuya repris", { n: (r.cloud_devices ?? 0) - (r.skipped ?? 0) }));
        load();
        scan();
      } catch (err) {
        qr = null;
        load();
        toast(err.message, 'alert');
      }
    }, 3000);
  }

  onMount(() => () => clearTimeout(pollTimer));
</script>

<p class="muted">{tr("Prises, ampoules et interrupteurs Wi-Fi Tuya (LSC Action, Lidl, Silvercrest…), pilotés directement sur le réseau, sans le cloud. Il faut une fois la « clé locale » de chaque appareil.")}</p>

{#if cfg}
  {#if !embedded}
    <label class="check big">
      <input type="checkbox" checked={cfg.enabled} onchange={(e) => save((list) => list, e.currentTarget.checked)} />
      <strong>{tr("Activer Tuya")}</strong>
      {#if status?.detail}<span class="muted">— {status.detail}</span>{/if}
    </label>
  {/if}

  <h2>{tr("Compte Smart Life")}</h2>
  {#if cloud?.state === 'connected' && !qr}
    <div class="account">
      <span class="dot" class:ok={!cloud.last_error}></span>
      <div class="txt">
        <strong>{tr("Compte relié")}</strong>
        <span>{cloud.live ? tr("Un appareil ajouté dans Smart Life arrive ici tout seul.") : tr("Les nouveaux appareils sont cherchés toutes les 6 h.")}</span>
        <span>{cloud.last_sync ? tr("Dernière synchro : {ago}", { ago: ago(cloud.last_sync) }) : tr("Première synchro en cours…")}</span>
        {#if cloud.last_error}<span class="err">{cloud.last_error}</span>{/if}
      </div>
    </div>
    <div class="row">
      <button class="btn" disabled={syncing} onclick={() => sync()}>{syncing ? tr("Recherche dans Smart Life…") : tr("Chercher mes nouveaux appareils")}</button>
      <button class="btn quiet" disabled={leaving} onclick={leave}>{tr("Déconnecter le compte")}</button>
    </div>
    {#if cloud.removed?.length}
      <h3>{tr("Retirés de Heim")}</h3>
      <p class="muted small">{tr("Toujours dans Smart Life. Heim ne les remet pas tout seul, puisque vous les avez retirés.")}</p>
      <ul class="rows">
        {#each cloud.removed as r (r.id)}
          <li>
            <div class="txt"><strong>{r.name || r.id}</strong></div>
            <button class="btn quiet small" disabled={syncing} onclick={() => sync(r)}>{tr("Remettre")}</button>
          </li>
        {/each}
      </ul>
    {/if}
  {:else}
    {#if cloud?.state === 'reconnect'}
      <p class="err">{tr("Smart Life ne reconnaît plus Heim : scannez à nouveau un QR code. Vos appareils continuent de marcher.")}</p>
    {:else}
      <div class="account">
        <span class="dot"></span>
        <div class="txt"><strong>{tr("Aucun compte relié")}</strong></div>
      </div>
      <p class="muted">{tr("Le plus simple : reliez une fois votre compte Smart Life (ou Tuya Smart). Heim y lit vos appareils et leurs clés locales, puis les pilote en local. Ceux que vous ajouterez plus tard dans l'appli arriveront tout seuls.")}</p>
    {/if}
  {#if qr}
    <div class="qr">
      <div class="qrimg">{@html qr.svg}</div>
      <ol class="steps">
        <li>{tr("Ouvrez Smart Life sur votre téléphone, touchez le bouton de scan (en haut à droite de l'accueil).")}</li>
        <li>{tr("Scannez ce QR code, puis confirmez la connexion dans l'appli.")}</li>
        <li>{tr("Heim attend la confirmation et reprend les appareils tout seul.")}</li>
      </ol>
      <button class="btn quiet" onclick={() => (qr = null)}>{tr("Annuler")}</button>
    </div>
  {:else}
    <form class="manual" onsubmit={startQr}>
      <label for="tuya-code">{tr("Code utilisateur Smart Life")}</label>
      <input id="tuya-code" class="input" bind:value={userCode} oninput={() => (codeTouched = true)} placeholder={tr("ex. a1B2c3")} autocomplete="off" />
      <span class="muted small">{tr("Dans l'appli : Moi › Réglages (roue dentée) › Compte et sécurité › Code utilisateur.")}</span>
      <button class="btn" type="submit" disabled={qrBusy || !userCode.trim()}>{qrBusy ? tr("Connexion…") : tr("Afficher le QR code")}</button>
    </form>
  {/if}
  {/if}
  {#if qrResult}
    <p class="muted">{tr("{total} appareil(s) dans le compte : {added} ajouté(s), {updated} mis à jour, {skipped} ignoré(s) (sous-appareils de passerelle, caméras…).", { total: qrResult.cloud_devices ?? 0, added: qrResult.added ?? 0, updated: qrResult.updated ?? 0, skipped: qrResult.skipped ?? 0 })}</p>
    {#if qrResult.skipped_names?.length}
      <p class="muted small">{tr("Vus dans Smart Life mais impossibles à piloter en local : {names}.", { names: qrResult.skipped_names.join(', ') })}</p>
    {/if}
  {/if}

  <h2>{tr("Appareils")}</h2>
  {#if !cfg.devices.length}
    <p class="muted">{tr("Aucun appareil pour l'instant.")}</p>
  {:else}
    <ul class="rows">
      {#each cfg.devices as d (d.id)}
        {@const s = deviceState(d)}
        <li>
          <span class="dot" class:ok={s.ok} class:bad={s.bad}></span>
          <div class="txt">
            <strong>{d.name}</strong>
            <span>{d.product_name ?? d.category ?? ''}{d.ip ? ` · ${d.ip}` : ''}{d.version ? ` · v${d.version}` : ''} · {s.text}</span>
          </div>
          <button class="mini" aria-label={tr("Modifier {name}", { name: d.name })} onclick={() => (editing = { ...d, key: '' })}><Icon name="pencil" size={16} /></button>
          <button class="mini" aria-label={tr("Retirer {name}", { name: d.name })} onclick={() => remove(d)}><Icon name="close" size={16} /></button>
        </li>
        {#if editing?.id === d.id}
          <li class="edit">
            <form onsubmit={saveEdit}>
              <input class="input" bind:value={editing.name} placeholder={tr("Nom")} />
              <input class="input" bind:value={editing.ip} placeholder={tr("Adresse IP (vide : trouvée toute seule)")} inputmode="decimal" />
              <select class="input" bind:value={editing.version}>
                <option value="">{tr("Version : automatique")}</option>
                <option value="3.3">3.3</option><option value="3.4">3.4</option><option value="3.5">3.5</option>
              </select>
              <input class="input" bind:value={editing.key} placeholder={tr("Clé enregistrée ✓ — saisir une nouvelle clé pour la remplacer")} autocomplete="off" />
              <div class="row">
                <button class="btn" type="submit">{tr("Enregistrer")}</button>
                <button class="btn quiet" type="button" onclick={() => (editing = null)}>{tr("Annuler")}</button>
              </div>
            </form>
          </li>
        {/if}
      {/each}
    </ul>
  {/if}

  <div class="row">
    <label class="btn">
      <Icon name="plus" size={18} /> {tr("Importer devices.json")}
      <input type="file" accept=".json,application/json" onchange={importFile} hidden />
    </label>
    <button class="btn quiet" onclick={() => (adding = !adding)}>{tr("Ajouter à la main")}</button>
    <button class="btn quiet" disabled={scanning} onclick={scan}>{scanning ? tr("Écoute du réseau…") : tr("Chercher sur le réseau")}</button>
  </div>

  {#if adding}
    <form class="manual" onsubmit={addManual}>
      <input class="input" bind:value={draft.name} placeholder={tr("Nom (Prise salon)")} />
      <input class="input" bind:value={draft.id} placeholder={tr("Identifiant (bf…)")} autocomplete="off" />
      <input class="input" bind:value={draft.key} placeholder={tr("Clé locale (16 caractères)")} autocomplete="off" />
      <input class="input" bind:value={draft.ip} placeholder={tr("Adresse IP (facultatif)")} inputmode="decimal" />
      <select class="input" bind:value={draft.category}>
        <option value="cz">{tr("Prise")}</option>
        <option value="kg">{tr("Interrupteur")}</option>
        <option value="dj">{tr("Ampoule")}</option>
      </select>
      <button class="btn" type="submit" disabled={!draft.id || draft.key.length !== 16}>{tr("Ajouter")}</button>
    </form>
  {/if}

  {#if found}
    <h2>{tr("Sur le réseau")}</h2>
    {#if !found.length}
      <p class="muted">{tr("Aucun appareil Tuya entendu en 6 secondes. Ils s'annoncent toutes les 5 s quand ils sont branchés et sur le même réseau que Heim.")}</p>
    {:else}
      <ul class="rows">
        {#each found as a (a.id)}
          <li>
            <span class="dot" class:ok={known(a.id)}></span>
            <div class="txt"><strong class="num">{a.id}</strong><span>{a.ip} · v{a.version}{known(a.id) ? tr(" · déjà dans Heim") : tr(" · clé locale à fournir")}</span></div>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}

  <h2>{tr("Obtenir les clés locales")}</h2>
  <p class="muted small">{tr("Autre méthode, avec un compte développeur Tuya :")}</p>
  <ol class="steps">
    <li>{tr("Créez un compte gratuit sur")} <strong>{tr("platform.tuya.com")}</strong>{tr(", puis un « Cloud Project » (région Europe centrale).")}</li>
    <li>{tr("Dans le projet :")} <em>{tr("Devices")}</em> &gt; <em>{tr("Link App Account")}</em>{tr(", et scannez le QR code avec l'application Smart Life ou LSC Smart Connect. Vos appareils apparaissent.")}</li>
    <li>{tr("Sur votre PC :")} <code>pip install tinytuya</code> {tr("puis")} <code>python -m tinytuya wizard</code>{tr(", avec l'« Access ID » et l'« Access Secret » du projet.")}</li>
    <li>{tr("Importez ici le fichier")} <code>devices.json</code> {tr("qu'il a créé. Heim reconnaît tout seul prises, ampoules et interrupteurs.")}</li>
  </ol>
  <p class="muted small">{tr("Si un appareil est aussi relié à Home Assistant par LocalTuya ou Tuya Local, coupez-le là-bas : beaucoup d'appareils Tuya n'acceptent qu'une connexion locale à la fois. Les appareils sur pile (sonnettes, capteurs) dorment et ne parlent qu'au cloud : ils ne marchent pas en local. Changer le Wi-Fi ou réappairer un appareil change sa clé : avec le compte Smart Life relié, Heim la reprend tout seul ; sinon, réimportez le fichier.")}</p>
{/if}

<style>
  h2 {
    margin-top: 28px !important;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .check input {
    width: 22px;
    height: 22px;
    accent-color: var(--ink);
  }

  .big {
    margin: 14px 0;
    font-size: 18px;
  }

  .rows {
    list-style: none;
    margin: 0 0 14px;
    padding: 0;
  }

  .rows li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }

  .rows li.edit {
    display: block;
  }

  .dot {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--line);
  }

  .dot.ok {
    background: var(--moss);
  }

  .dot.bad {
    background: var(--alert);
  }

  .txt {
    flex: 1;
    display: grid;
    min-width: 0;
  }

  .txt span {
    font-size: 14px;
    color: var(--muted);
    overflow-wrap: anywhere;
  }

  h3 {
    margin: 18px 0 4px;
    font-size: 17px;
  }

  .account {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 0 0 12px;
  }

  .err,
  .txt .err {
    color: var(--alert);
  }


  .mini {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: 50%;
    background: var(--surface-2);
    color: var(--muted);
  }

  form,
  .manual {
    display: grid;
    gap: 10px;
    max-width: 460px;
    margin: 10px 0;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }

  label.btn {
    cursor: pointer;
  }

  .steps {
    padding-left: 22px;
    display: grid;
    gap: 8px;
  }

  code {
    font-size: 14px;
    padding: 1px 5px;
    border-radius: 5px;
    background: var(--surface-2);
  }

  .small {
    font-size: 14px;
  }

  .qr {
    display: grid;
    gap: 12px;
    justify-items: start;
    margin: 10px 0;
  }

  .qrimg {
    background: #fff;
    padding: 10px;
    border-radius: 12px;
    width: 240px;
  }

  .qrimg :global(svg) {
    display: block;
    width: 100%;
    height: auto;
  }
</style>

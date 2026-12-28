<script>
  // Les blocs d'une page de plugin. Le plugin décrit, Heim dessine : tout est du texte, sauf le
  // QR code, que Heim a fabriqué lui-même.
  import { untrack } from 'svelte';
  import { tr } from '../../lib/i18n.js';
  import { copyText } from '../../lib/clipboard.js';
  import { toast } from '../../lib/store.svelte.js';
  import Self from './PluginBlocks.svelte';

  let { blocks = [], act, busy = null, path = '' } = $props();

  // Ce qui est en train d'être saisi survit au rafraîchissement de la page.
  let typed = $state({});
  let open = $state(null);

  const value = (form, f) => typed[form]?.[f.key] ?? f.value ?? (f.type === 'boolean' ? false : f.type === 'select' ? (f.options?.[0]?.[0] ?? '') : '');
  function set(form, key, v) {
    typed[form] = { ...untrack(() => typed[form]), [key]: v };
  }

  async function submit(e, id, form) {
    e.preventDefault();
    const params = {};
    for (const f of form.fields) {
      const v = value(id, f);
      params[f.key] = f.type === 'number' && v !== '' ? Number(v) : v;
    }
    if (await act(form.submit, params)) {
      typed[id] = {};
      if (open === id) open = null;
    }
  }

  async function pick(e, b) {
    const input = e.currentTarget;
    const file = input.files?.[0];
    if (file) await act(b.button, { content: await file.text() });
    input.value = '';
  }

  async function copy(text) {
    try {
      await copyText(text);
      toast(tr("Copié"));
    } catch {
      toast(tr("Copie impossible : sélectionnez le texte à la main"), 'alert');
    }
  }

  const cls = (b, small = false) => `btn${b.style === 'quiet' ? ' quiet' : b.style === 'danger' ? ' danger' : ''}${small ? ' small' : ''}`;
</script>

{#snippet button(b, small = false)}
  <button type="button" class={cls(b, small)} disabled={Boolean(busy)} onclick={() => act(b)}>{busy === b.action + JSON.stringify(b.params ?? {}) ? tr("Un instant…") : b.label}</button>
{/snippet}

{#snippet formOf(form, id)}
  <form class="form" onsubmit={(e) => submit(e, id, form)}>
    {#each form.fields as f (f.key)}
      {#if f.type === 'boolean'}
        <label class="check"><input type="checkbox" checked={value(id, f)} onchange={(e) => set(id, f.key, e.currentTarget.checked)} /> {f.label}</label>
      {:else}
        <label class="field">
          <span>{f.label}</span>
          {#if f.type === 'select'}
            <select class="input" value={value(id, f)} onchange={(e) => set(id, f.key, e.currentTarget.value)}>
              {#each f.options ?? [] as [v, label] (v)}<option value={v}>{label}</option>{/each}
            </select>
          {:else}
            <input
              class="input"
              type={f.type === 'password' ? 'password' : f.type === 'number' ? 'number' : 'text'}
              step="any"
              value={value(id, f)}
              oninput={(e) => set(id, f.key, e.currentTarget.value)}
              placeholder={f.placeholder ?? ''}
              required={f.required}
              autocomplete="off"
              autocapitalize="off"
              spellcheck="false"
            />
          {/if}
          {#if f.help}<small class="muted">{f.help}</small>{/if}
        </label>
      {/if}
    {/each}
    <button class={cls(form.submit)} type="submit" disabled={Boolean(busy)}>{busy === form.submit.action + JSON.stringify(form.submit.params ?? {}) ? tr("Un instant…") : form.submit.label}</button>
  </form>
{/snippet}

{#each blocks as b, i (i)}
  {@const id = `${path}${i}:${b.submit?.action ?? ''}`}
  {#if b.kind === 'heading'}
    <h2>{b.text}</h2>
  {:else if b.kind === 'text'}
    <p class={b.tone}>{b.text}</p>
  {:else if b.kind === 'status'}
    <div class="status">
      <span class="dot {b.tone}"></span>
      <div class="txt"><strong>{b.title}</strong>{#each b.lines as l, n (n)}<span>{l}</span>{/each}</div>
    </div>
  {:else if b.kind === 'buttons'}
    <div class="row">{#each b.buttons as x (x.action + x.label)}{@render button(x)}{/each}</div>
  {:else if b.kind === 'form'}
    {@render formOf(b, id)}
  {:else if b.kind === 'list'}
    {#if b.rows.length}
      <ul class="rows">
        {#each b.rows as r (r.id)}
          {@const rid = `${path}${i}:${r.id}`}
          <li>
            <span class="dot {r.tone}"></span>
            <div class="txt"><strong>{r.title}</strong>{#each r.lines ?? [] as l, n (n)}<span>{l}</span>{/each}</div>
            {#if r.form}<button type="button" class="btn quiet small" aria-expanded={open === rid} onclick={() => (open = open === rid ? null : rid)}>{open === rid ? tr("Fermer") : tr("Modifier")}</button>{/if}
            {#if !r.form}{#each r.buttons ?? [] as x (x.action)}{@render button(x, true)}{/each}{/if}
          </li>
          {#if r.form && open === rid}
            <li class="edit">
              {@render formOf(r.form, rid)}
              <div class="row">{#each r.buttons ?? [] as x (x.action)}{@render button(x, true)}{/each}</div>
            </li>
          {/if}
        {/each}
      </ul>
    {:else if b.empty}
      <p class="muted">{b.empty}</p>
    {/if}
  {:else if b.kind === 'steps'}
    <ol class="steps">{#each b.steps as s, n (n)}<li>{s}</li>{/each}</ol>
  {:else if b.kind === 'qr' && b.svg}
    <div class="qr">{@html b.svg}</div>
  {:else if b.kind === 'file'}
    <label class={cls(b.button)} class:off={Boolean(busy)}>
      {b.button.label}
      <input type="file" accept={b.accept} disabled={Boolean(busy)} onchange={(e) => pick(e, b)} hidden />
    </label>
  {:else if b.kind === 'copy'}
    <textarea class="input copy" readonly rows="8" value={b.text}></textarea>
    <div class="row"><button type="button" class="btn" onclick={() => copy(b.text)}>{tr("Copier")}</button></div>
  {:else if b.kind === 'details'}
    <details>
      <summary>{b.title}</summary>
      <Self blocks={b.blocks} {act} {busy} path={`${path}${i}.`} />
    </details>
  {/if}
{/each}

<style>
  h2 {
    margin-top: 28px !important;
  }

  p {
    overflow-wrap: anywhere;
  }

  p.alert {
    color: var(--alert);
    font-weight: 600;
  }

  p.ok {
    color: var(--moss);
    font-weight: 600;
  }

  p.warn {
    font-weight: 600;
  }

  .form {
    display: grid;
    gap: 10px;
    max-width: 460px;
    margin: 10px 0;
  }

  .form .field {
    margin: 0;
  }

  .form .btn {
    justify-self: start;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .check input {
    width: 20px;
    height: 20px;
    accent-color: var(--ink);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    margin: 10px 0;
  }

  .status,
  .rows li {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .status {
    margin: 10px 0;
  }

  .rows {
    list-style: none;
    margin: 0 0 14px;
    padding: 0;
  }

  .rows li {
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }

  .rows li.edit {
    display: block;
  }

  .rows li .btn {
    flex: none;
  }

  .txt {
    flex: 1;
    display: grid;
    min-width: 0;
  }

  .txt strong,
  .txt span {
    overflow-wrap: anywhere;
  }

  .txt span {
    font-size: 14px;
    color: var(--muted);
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

  .dot.warn {
    background: var(--ember);
  }

  .dot.alert {
    background: var(--alert);
  }

  .steps {
    padding-left: 22px;
    display: grid;
    gap: 8px;
  }

  .qr {
    width: 240px;
    max-width: 100%;
    margin: 12px 0;
    border-radius: 16px;
    overflow: hidden;
    background: #fff;
  }

  .qr :global(svg) {
    display: block;
    width: 100%;
    height: auto;
  }

  .copy {
    width: 100%;
    font-family: ui-monospace, monospace;
    font-size: 12px;
  }

  details {
    margin: 14px 0;
  }

  summary {
    cursor: pointer;
    color: var(--muted);
    font-weight: 600;
  }

  label.off {
    opacity: 0.5;
  }
</style>

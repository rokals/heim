<script>
  // Une cuve et son niveau. Le fioul et le gaz ont une autre teinte que l'eau.
  let { percent = null, kind = 'rain', size = 58, low = false } = $props();
  const p = $derived(Math.min(100, Math.max(0, percent ?? 0)));
  const id = $props.id();
</script>

<svg width={size} height={size} viewBox="0 0 48 48" class:low class:oil={kind !== 'rain'} aria-hidden="true">
  <clipPath {id}><rect x="8" y="5" width="32" height="38" rx="8" /></clipPath>
  <g clip-path="url(#{id})">
    <rect class="empty" x="8" y="5" width="32" height="38" />
    <rect class="full" x="8" y={43 - (p / 100) * 38} width="32" height="38" />
  </g>
  <rect class="edge" x="8" y="5" width="32" height="38" rx="8" />
</svg>

<style>
  svg {
    display: block;
    --fluid: var(--focus);
  }

  .oil {
    --fluid: #a8793a;
  }

  .low {
    --fluid: var(--alert);
  }

  .empty {
    fill: var(--surface-2);
  }

  .full {
    fill: var(--fluid);
    transition: y 0.6s ease;
  }

  .edge {
    fill: none;
    stroke: var(--muted);
    stroke-width: 2;
  }
</style>

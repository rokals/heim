<script>
  // Le temps en dessin : soleil ou lune, nuage, et ce qui en tombe. Les couleurs suivent le thème.
  let { condition = 'cloudy', day = true, size = 32 } = $props();

  const star = $derived(['clear', 'partly_cloudy'].includes(condition));
  const cloud = $derived(condition !== 'clear');
  const falls = $derived(
    { drizzle: 'dots', rain: 'lines', heavy_rain: 'heavy', freezing_rain: 'mixed', snow: 'flakes', hail: 'balls', thunderstorm: 'bolt', fog: 'fog' }[condition],
  );
  const small = $derived(condition === 'partly_cloudy');
</script>

<svg width={size} height={size} viewBox="0 0 48 48" fill="none" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#if star}
    <g transform={small ? 'translate(13 -5) scale(.72)' : null}>
      {#if day === false}
        <path class="moon" d="M33 28.5A13 13 0 1 1 20.5 11 10.500 10.500 0 0 0 33 28.500z" />
      {:else}
        <circle class="sun" cx="24" cy="24" r="9" />
        <path class="ray" d="M24 6v4M24 38v4M6 24h4M38 24h4M11.300 11.300l2.800 2.800M33.900 33.900l2.800 2.800M11.300 36.700l2.800-2.800M33.900 14.100l2.800-2.800" />
      {/if}
    </g>
  {/if}
  {#if cloud}
    <path class="cloud" transform={falls ? 'translate(0 -5)' : small ? 'translate(-2 4)' : null} d="M14 36a8 8 0 0 1-.9-15.950A11.500 11.500 0 0 1 35 18.200 9 9 0 0 1 34.500 36z" />
  {/if}
  {#if falls === 'dots'}<path class="water" d="M17 37v1M24 39v1M31 37v1" />
  {:else if falls === 'lines'}<path class="water" d="M18 36l-2 6M25 36l-2 6M32 36l-2 6" />
  {:else if falls === 'heavy'}<path class="water" d="M15 36l-3 8M21 36l-3 8M27 36l-3 8M33 36l-3 8" />
  {:else if falls === 'mixed'}<path class="water" d="M18 36l-2 6M32 36l-2 6" /><path class="ice" d="M25 37v5M22.800 38.200l4.400 2.600M27.200 38.200l-4.400 2.600" />
  {:else if falls === 'flakes'}<path class="ice" d="M16 36.500v5M13.800 37.700l4.400 2.600M18.200 37.700l-4.400 2.600M31 36.500v5M28.800 37.700l4.400 2.600M33.200 37.700l-4.400 2.600M23.500 40v5M21.300 41.200l4.400 2.600M25.700 41.200l-4.400 2.600" />
  {:else if falls === 'balls'}<path class="ice ball" d="M17 38v.01M24 42v.01M31 38v.01" />
  {:else if falls === 'bolt'}<path class="bolt" d="M26 30l-6 8h6l-3 7" /><path class="water" d="M15 36l-2 5M34 36l-2 5" />
  {:else if falls === 'fog'}<path class="mist" d="M10 37h24M15 42h24" />
  {/if}
</svg>

<style>
  svg {
    display: block;
    flex: none;
    stroke-width: 2.6;
  }

  .sun {
    fill: #f5b32f;
  }

  .ray {
    stroke: #f5b32f;
  }

  .moon {
    fill: #8fa3c7;
  }

  .cloud {
    fill: color-mix(in srgb, var(--muted) 42%, var(--surface));
  }

  .water {
    stroke: var(--focus);
  }

  .ice {
    stroke: #7fb7d8;
  }

  .ball {
    stroke-width: 5;
  }

  .bolt {
    stroke: #f5b32f;
    stroke-width: 3;
  }

  .mist {
    stroke: var(--muted);
  }
</style>

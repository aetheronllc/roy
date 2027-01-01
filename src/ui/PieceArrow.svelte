<!-- Roy's mark. The pieces drift apart and come together when something is dropped on them. -->
<script lang="ts">
  let { together = false, size = 168 }: { together?: boolean; size?: number } = $props()

  // column, row, hue, then where the piece wanders off to and how it turns
  const pieces = [
    [2, 0, 2, -26, -14, -9], [3, 0, 0, 20, -22, 7],
    [2, 1, 4, -48, 4, 12], [3, 1, 2, 44, -8, -6],
    [2, 2, 6, -18, -6, 5], [3, 2, 5, 26, 6, 10],
    [0, 3, 1, -44, -20, -12], [1, 3, 6, -30, 12, 8], [2, 3, 4, -6, 4, -4],
    [3, 3, 0, 10, 10, 6], [4, 3, 5, 34, -12, -8], [5, 3, 3, 52, 8, 14],
    [1, 4, 1, -38, 22, 6], [2, 4, 7, -12, 18, -10], [3, 4, 3, 16, 24, 8], [4, 4, 0, 40, 20, -6],
    [2, 5, 1, -16, 34, 9], [3, 5, 7, 20, 38, -12],
  ] as const
</script>

<svg class={{ together }} width={size} height={size} viewBox="-60 -30 240 200" aria-hidden="true">
  {#each pieces as [c, r, hue, dx, dy, turn], i (i)}
    <rect
      x={c * 20 + 1}
      y={r * 20 + 1}
      width="18"
      height="18"
      rx="3.5"
      style:fill="var(--hue-{hue})"
      style:--to="translate({dx}px, {dy}px) rotate({turn}deg)"
      style:transition-delay="{i * 9}ms"
    />
  {/each}
</svg>

<style>
  rect {
    transform-box: fill-box;
    transform-origin: center;
    transform: var(--to);
    transition: transform 0.35s cubic-bezier(0.2, 1.2, 0.4, 1);
  }
  .together rect {
    transform: none;
  }
</style>

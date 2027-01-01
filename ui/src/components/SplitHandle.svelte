<script lang="ts">
  let {
    direction,
    label,
    onResize,
  }: {
    direction: 'vertical' | 'horizontal';
    label: string;
    onResize: (delta: number) => void;
  } = $props();

  function pointerDown(event: PointerEvent): void {
    event.preventDefault();
    let lastX = event.clientX;
    let lastY = event.clientY;
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    const move = (moveEvent: PointerEvent): void => {
      const delta = direction === 'vertical' ? moveEvent.clientX - lastX : moveEvent.clientY - lastY;
      lastX = moveEvent.clientX;
      lastY = moveEvent.clientY;
      onResize(delta);
    };
    const up = (): void => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', up);
      handle.removeEventListener('pointercancel', up);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up);
    handle.addEventListener('pointercancel', up);
  }

  function keydown(event: KeyboardEvent): void {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight' && event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    const horizontal = event.key === 'ArrowLeft' || event.key === 'ArrowRight';
    if ((direction === 'vertical') !== horizontal) return;
    const sign = event.key === 'ArrowRight' || event.key === 'ArrowDown' ? 1 : -1;
    onResize(sign * 16);
  }
</script>

<button
  type="button"
  class="split-handle {direction}"
  tabindex="0"
  aria-label={label}
  onpointerdown={pointerDown}
  onkeydown={keydown}
></button>

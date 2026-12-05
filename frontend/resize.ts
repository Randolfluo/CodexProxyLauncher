type Point = { screenX: number; screenY: number };
type Size = { width: number; height: number };

export function draggedSize(start: Point & Size, pointer: Point): Size {
  return {
    width: start.width + pointer.screenX - start.screenX,
    height: start.height + pointer.screenY - start.screenY,
  };
}

export function startResizeGrip(button: HTMLButtonElement, resize: (size: Size) => Promise<unknown>,
  reportError: (error: unknown) => void) {
  let start: (Point & Size & { id: number }) | undefined;
  let latest: Size | undefined;
  let resizing = false;

  async function applySizes() {
    if (resizing) return;
    resizing = true;
    try {
      while (latest) {
        const size = latest;
        latest = undefined;
        await resize(size);
      }
    } catch (error) {
      latest = undefined;
      reportError(error);
    } finally {
      resizing = false;
    }
  }

  button.addEventListener("pointerdown", event => {
    if (event.button !== 0 || button.hidden) return;
    button.focus();
    start = { id: event.pointerId, screenX: event.screenX, screenY: event.screenY,
      width: window.innerWidth, height: window.innerHeight };
    button.setPointerCapture(event.pointerId);
    event.preventDefault();
  });
  button.addEventListener("pointermove", event => {
    if (!start || event.pointerId !== start.id) return;
    latest = draggedSize(start, event);
    void applySizes();
  });
  button.addEventListener("lostpointercapture", () => { start = undefined; });
}

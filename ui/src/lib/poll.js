// Transport du POC : polling. Si la sonde (PROBE.md) montre un flux SSE/WS,
// c'est le seul module à réécrire.
export function poller(fn, everyMs, onError) {
  let stopped = false;
  let timer = null;

  async function tick() {
    if (stopped) return;
    try {
      await fn();
    } catch (e) {
      onError?.(e);
    }
    if (!stopped) timer = setTimeout(tick, everyMs);
  }

  tick();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}

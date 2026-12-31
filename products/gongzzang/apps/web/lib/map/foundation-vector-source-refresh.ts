import { foundationVectorBandSourceIds } from "@/lib/map/foundation-vector-fill-layers";
import type { TileLayers } from "@/lib/map/tile-layers";

type RefreshMapboxBridge = {
  getSource?: (id: string) => { setTiles?: (tiles: string[]) => void } | undefined;
};

/**
 * Points the sources of the layers that were drawn anew at their new tiles. Unfolded admin edits are not a tile source:
 * they arrive through the separate map edit overlay (`map-edit-overlay.ts`).
 */
export function refreshFoundationVectorSources(
  mapbox: RefreshMapboxBridge,
  previous: TileLayers,
  next: TileLayers,
): void {
  for (const [name, { tiles }] of Object.entries(next)) {
    if (!previous[name] || previous[name].tiles === tiles) continue;
    // Every zoom band of the layer reads the same tiles.
    for (const id of foundationVectorBandSourceIds(name))
      mapbox.getSource?.(id)?.setTiles?.([tiles]);
  }
}

/**
 * Creates an abortable poll loop with one in-flight request and bounded backoff. A hidden tab asks
 * nothing, and asks at once when it is shown again.
 *
 * Generic over what is polled so the map edit overlay reuses the same loop instead of a second copy.
 */
export function startFoundationVectorManifestPolling<T>(options: {
  fetchManifest: (
    signal: AbortSignal,
    previous?: T,
    etag?: string,
  ) => Promise<{ manifest: T; etag?: string }>;
  onManifest: (manifest: T, etag?: string) => void;
  onError?: (error: unknown) => void;
  intervalMs: number;
  random?: () => number;
  initialManifest?: T;
  initialEtag?: string;
  startImmediately?: boolean;
}): () => void {
  const controller = new AbortController();
  let previous: T | undefined = options.initialManifest;
  let etag: string | undefined = options.initialEtag;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let inFlight = false;
  let stopped = false;
  let failures = 0;
  const { intervalMs } = options;
  const tab = typeof document === "undefined" ? undefined : document;
  const random = options.random ?? Math.random;

  const schedule = (delay: number) => {
    if (!stopped) timer = setTimeout(run, delay);
  };
  const run = async () => {
    if (stopped || inFlight || tab?.visibilityState === "hidden") return;
    inFlight = true;
    try {
      const result = await options.fetchManifest(controller.signal, previous, etag);
      previous = result.manifest;
      etag = result.etag ?? etag;
      failures = 0;
      options.onManifest(result.manifest, result.etag);
      schedule(intervalMs);
    } catch (error) {
      if (!stopped && !controller.signal.aborted) {
        failures = Math.min(failures + 1, 5);
        options.onError?.(error);
        schedule(Math.min(intervalMs * 2 ** failures, 60_000) + Math.floor(random() * 250));
      }
    } finally {
      inFlight = false;
    }
  };
  const onVisibilityChange = () => {
    if (tab?.visibilityState === "hidden") return;
    clearTimeout(timer);
    void run();
  };
  tab?.addEventListener("visibilitychange", onVisibilityChange);
  if (options.startImmediately === false) schedule(intervalMs);
  else void run();
  return () => {
    stopped = true;
    tab?.removeEventListener("visibilitychange", onVisibilityChange);
    controller.abort();
    if (timer) clearTimeout(timer);
  };
}

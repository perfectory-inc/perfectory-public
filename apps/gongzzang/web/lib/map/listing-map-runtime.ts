import { debounce } from "es-toolkit";
import type { Fault } from "@/lib/fault-line";
import { DEAL_PRESS_LAYER_IDS } from "@/lib/map/deal-prices";
import {
  COMPLEX_CLICK_YIELDS_TO_UNITS,
  foundationVectorFillLayerId,
  foundationVectorUnitLayerIds,
  registerFoundationVectorRuntimeUnit,
} from "@/lib/map/foundation-vector-fill-layers";
import { validateFoundationVectorManifest } from "@/lib/map/foundation-vector-layer-registry";
import {
  refreshFoundationVectorSources,
  startFoundationVectorManifestPolling,
} from "@/lib/map/foundation-vector-source-refresh";
import {
  LISTING_PRESS_LAYER_IDS,
  type ListingPoint,
  nearestListing,
} from "@/lib/map/listing-points";
import {
  applyMapEditOverlay,
  fetchMapEditOverlay,
  MAP_EDIT_OVERLAY_UNITS,
  type MapEditOverlay,
  mapEditOverlayFillLayerId,
  registerMapEditOverlayLayers,
} from "@/lib/map/map-edit-overlay";
import {
  fetchVectorTileRuntimeManifest,
  type VectorTileRuntimeManifest,
} from "@/lib/map/vector-tile-manifest";
import { env } from "@/lib/public-env";

export type MapboxGLLike = {
  addSource?: (id: string, src: Record<string, unknown>) => void;
  addLayer?: (layer: Record<string, unknown>, beforeId?: string) => void;
  getSource?: (id: string) => unknown;
  getLayer?: (id: string) => unknown;
  getCanvas?: () => HTMLCanvasElement | null;
  on?: (event: string, layer: string, handler: (e: unknown) => void) => void;
  isStyleLoaded?: () => boolean;
  /** The style the map draws by. Unlike `isStyleLoaded`, its own mark does not wait for the tiles in sight. */
  readonly style?: { readonly _loaded?: boolean };
  once?: (event: string, handler: () => void) => void;
  project?: (at: unknown) => { x: number; y: number };
  setFilter?: (layerId: string, filter: unknown[] | null) => void;
  setLayoutProperty?: (
    layerId: string,
    name: string,
    value: unknown,
    options?: { readonly validate: boolean },
  ) => void;
  queryRenderedFeatures?: (
    point: unknown,
    options?: { layers?: readonly string[] },
  ) => readonly unknown[];
};

export type LngLat = { readonly lng: number; readonly lat: number };
/** What was pressed, and where. */
type OnPress = (id: string, at: LngLat | undefined) => void;

type MapboxLayerApi = MapboxGLLike & {
  addSource: NonNullable<MapboxGLLike["addSource"]>;
  addLayer: NonNullable<MapboxGLLike["addLayer"]>;
};

const MAPBOX_POLL_INTERVAL_MS = 100;
const MAPBOX_POLL_TIMEOUT_MS = 6_000;
/** How much longer a map that has drawn nothing at all is waited for: its files are on a slow way. */
const MAPBOX_SLOW_TIMEOUT_MS = 30_000;

export async function setupMapboxRuntime(
  map: naver.maps.Map,
  cleanups: Array<() => void>,
  isCancelled: () => boolean,
  onParcelClick: OnPress,
  onListingClick: (point: ListingPoint, at: LngLat | undefined) => void,
  onMapboxReady: (mb: MapboxGLLike) => void,
  onComplexClick: OnPress,
): Promise<void> {
  cleanups.push(dropDrags(map.getElement()));
  // Read while the map gets ready, not after it: on a slow line that is a second more without our layers.
  const manifestRead = loadFoundationPlatformVectorTileRuntimeManifest();
  const mb = await waitForMapbox(map, isCancelled);
  if (isCancelled()) return;
  if (process.env.NODE_ENV !== "production") {
    (window as unknown as Record<string, unknown>).__listingMb = mb;
  }

  await waitForMapboxStyle(mb, isCancelled);
  if (isCancelled()) return;
  cleanups.push(letMapRest(mb));

  // The runtime manifest (v2) is the one answer to what the map draws.
  const runtimeManifest = await manifestRead;
  setupPolygonLayers(mb, onParcelClick, runtimeManifest, onComplexClick);
  // The listing map draws the dots themselves (lib/map/use-listing-map.ts).
  registerListingClick(mb, onListingClick);
  pointAtListings(map, mb);
  if (isCancelled()) return;
  for (const unit of MAP_EDIT_OVERLAY_UNITS) {
    const stopMapEditOverlay = startMapEditOverlay(mb, unit);
    if (stopMapEditOverlay) cleanups.push(stopMapEditOverlay);
  }
  if (runtimeManifest) {
    let activeRuntimeManifest = runtimeManifest;
    const stopRuntimeManifestPolling = startFoundationVectorManifestPolling({
      initialManifest: runtimeManifest,
      intervalMs: TILE_MANIFEST_POLL_INTERVAL_MS,
      startImmediately: false,
      fetchManifest: async (signal, previous, etag) => {
        const result = await fetchVectorTileRuntimeManifest(fetch, undefined, {
          signal,
          previous,
          etag,
        });
        return { manifest: result.manifest, etag: result.etag };
      },
      onManifest: (next) => {
        try {
          refreshFoundationVectorSources(
            mb as unknown as Parameters<typeof refreshFoundationVectorSources>[0],
            activeRuntimeManifest,
            next,
          );
          activeRuntimeManifest = next;
        } catch (error) {
          logMapLayerFailure("vector-tile-runtime-manifest-refresh", error, {
            kind: "core",
            source: "foundation-platform",
          });
        }
      },
      onError: (error) =>
        logMapLayerFailure("vector-tile-runtime-manifest-poll", error, {
          kind: "core",
          source: "foundation-platform",
        }),
    });
    cleanups.push(stopRuntimeManifestPolling);
  }
  onMapboxReady(mb);
}

/**
 * Whether `ready` came true, or the map is no longer wanted, in the time a map has. A browser draws nothing in a hidden
 * tab, and the map does not go on without drawing: that time does not count.
 */
async function comes(
  ready: () => boolean,
  isCancelled: () => boolean,
  within = MAPBOX_POLL_TIMEOUT_MS,
): Promise<boolean> {
  const step = MAPBOX_POLL_INTERVAL_MS;
  for (let waited = 0; waited < within; waited = document.hidden ? 0 : waited + step) {
    if (isCancelled() || ready()) return true;
    await new Promise((r) => setTimeout(r, step));
  }
  return false;
}

async function waitForMapbox(
  naverMap: naver.maps.Map,
  isCancelled: () => boolean,
): Promise<MapboxGLLike> {
  const map = naverMap as unknown as { _mapbox: MapboxGLLike };
  const given = () => typeof map._mapbox?.addSource === "function";
  const settled = () => given() || drawnWithPictures(naverMap.getElement());
  if (!(await comes(given, isCancelled))) await comes(settled, isCancelled, MAPBOX_SLOW_TIMEOUT_MS);
  if (isCancelled() || given()) return map._mapbox;
  throw new LayersMissing("the map gave no place for layers");
}

/** The map stands, but there is nothing to draw our layers on. */
class LayersMissing extends Error {}

/** On a weak graphics device the map falls back to pictures 256 pixels wide; its logo and buttons are far smaller. */
const drawnWithPictures = (container: HTMLElement | null) =>
  [...(container?.querySelectorAll("img") ?? [])].some(({ naturalWidth }) => naturalWidth >= 128);

/** What to report of a map that failed. */
export function faultOf(error: unknown, container: HTMLElement | null): Fault {
  if (!(error instanceof LayersMissing)) return "map_failed";
  return drawnWithPictures(container) ? "map_raster_fallback" : "map_layers_missing";
}

/** How long after its last tile a map has let go of those it no longer shows, if it is going to. */
const REST_AFTER_MS = 300;

/**
 * Lets the map come to rest. A tile it zoomed away from is held while its letters fade, and let go only as nothing fades
 * or as the tiles are looked over: letters of Naver's own that stand in both tiles are put on and off at every frame, so
 * the map draws without end and never says `idle`, which the list, the complexes in sight and the tags wait for. Setting
 * what is set already has the tiles looked over.
 */
export function letMapRest(mb: MapboxGLLike): () => void {
  const map = mb as {
    on?: (event: string, handler: () => void) => void;
    getRenderWorldCopies?: () => boolean;
    setRenderWorldCopies?: (copies: boolean | undefined) => void;
  };
  const lookOver = debounce(
    () => map.setRenderWorldCopies?.(map.getRenderWorldCopies?.()),
    REST_AFTER_MS,
  );
  map.on?.("moveend", lookOver);
  map.on?.("sourcedata", lookOver);
  return () => lookOver.cancel();
}

/**
 * Layers can be put on a map from the moment its style is read. `isStyleLoaded` comes much later: it waits for Naver's
 * own pictures and every tile in sight, seconds on a phone's line.
 */
async function waitForMapboxStyle(mb: MapboxGLLike, isCancelled: () => boolean): Promise<void> {
  const read = () => mb.style?._loaded ?? mb.isStyleLoaded?.() ?? false;
  if (await comes(read, isCancelled)) return;
  // Without its style a map throws at whatever is put on it.
  if (mb.style?._loaded === false) throw new LayersMissing("the map's style did not load");
}

/**
 * Registers every Foundation polygon unit the runtime manifest describes.
 *
 * Exported because this is where "which polygons does a manifest put on the map" is decided, and
 * the answers that matter — an unpromoted unit draws nothing and breaks nothing, a unit this client
 * does not own is skipped while the others draw, a drifted owned unit draws none of them — are not
 * observable from {@link setupMapboxRuntime}, which needs a live Naver GL bridge first.
 */
export function setupPolygonLayers(
  mb: MapboxGLLike,
  onParcelClick: OnPress,
  runtimeManifest: VectorTileRuntimeManifest | null,
  onComplexClick: OnPress,
): void {
  if (!hasMapboxLayerApi(mb)) {
    console.warn("[ListingMap] mapbox addSource/addLayer unavailable; polygon layer setup skipped");
    return;
  }
  const runtime = acceptRuntimeManifest(runtimeManifest);
  if (!runtime) return;
  // `complex` first, so it is the bottom of this repo's stack even before any `beforeId` applies:
  // an industrial complex is the context a listing sits in, and it must never be what a user's
  // click or eye lands on instead of the parcel or the marker.
  setupComplexLayers(mb, runtime, onComplexClick);
  // Regulation zones next: above the complex context, under the parcels.
  setupZoningLayers(mb, runtime);
  setupParcelLayers(mb, onParcelClick, runtime);
  setupAdminLayers(mb, runtime);
}

/**
 * Runs the registry gate once for the whole runtime manifest, and drops the manifest entirely if an
 * owned unit drifted: the gate is a statement about the document, not about one layer.
 */
function acceptRuntimeManifest(
  runtimeManifest: VectorTileRuntimeManifest | null,
): VectorTileRuntimeManifest | null {
  if (!runtimeManifest) return null;
  try {
    validateFoundationVectorManifest(runtimeManifest);
    return runtimeManifest;
  } catch (err) {
    logMapLayerFailure("vector-tile-runtime-manifest", err, {
      kind: "core",
      source: "foundation-platform",
    });
    return null;
  }
}

function hasMapboxLayerApi(mb: MapboxGLLike): mb is MapboxLayerApi {
  return typeof mb.addSource === "function" && typeof mb.addLayer === "function";
}

function setupParcelLayers(
  mb: MapboxLayerApi,
  onParcelClick: OnPress,
  runtimeManifest: VectorTileRuntimeManifest,
): void {
  try {
    if (!runtimeManifest.publication_units.parcels) {
      logMapLayerUnavailable("parcels");
      return;
    }
    const registered = registerFoundationVectorRuntimeUnit(mb, runtimeManifest, "parcels");
    if (registered.length > 0) registerParcelClick(mb, onParcelClick);
  } catch (err) {
    logMapLayerFailure("parcels-fill", err, { kind: "core", source: "parcels" });
  }
}

export function registerParcelClick(mb: MapboxGLLike, onParcelClick: OnPress): void {
  if (typeof mb.on !== "function") return;
  const handler = (e: unknown) => {
    const evt = e as {
      point?: unknown;
      lngLat?: LngLat;
      features?: Array<{ properties?: { pnu?: string } }>;
    };
    // A press on a listing's dot or a price opens that, not the parcel under it as well.
    if (standsAt(mb, evt.point)) return;
    const pnu = evt.features?.[0]?.properties?.pnu;
    if (typeof pnu === "string" && pnu.length > 0) onParcelClick(pnu, evt.lngLat);
  };
  for (const layerId of fillsOf(mb, "parcels")) mb.on("click", layerId, handler);
}

/** The unit's own fill always, and the lower zoom bands' fills the map carries: a press is heard wherever it is drawn. */
const fillsOf = (mb: MapboxGLLike, unit: string) =>
  new Set([foundationVectorFillLayerId(unit), ...foundationVectorUnitLayerIds(mb, unit, "fill")]);

function setupAdminLayers(mb: MapboxLayerApi, runtimeManifest: VectorTileRuntimeManifest): void {
  try {
    if (!runtimeManifest.publication_units.admin) {
      logMapLayerUnavailable("admin");
      return;
    }
    const registered = registerFoundationVectorRuntimeUnit(mb, runtimeManifest, "admin");
    if (registered.length > 0) registerMapEditOverlayLayers(mb, "admin");
  } catch (err) {
    logMapLayerFailure("admin-fill", err, { kind: "optional", source: "admin" });
  }
}

/**
 * Draws the 용도지역지구 regulation zones, every family filtered out until its toggle is pressed.
 * An environment that has not promoted the unit draws none and keeps everything else.
 */
function setupZoningLayers(mb: MapboxLayerApi, runtimeManifest: VectorTileRuntimeManifest): void {
  try {
    if (!runtimeManifest.publication_units.zoning) {
      logMapLayerUnavailable("zoning");
      return;
    }
    registerFoundationVectorRuntimeUnit(mb, runtimeManifest, "zoning");
  } catch (err) {
    logMapLayerFailure("zoning-fill", err, { kind: "optional", source: "zoning" });
  }
}

/**
 * Draws the industrial-complex designation boundaries.
 *
 * A Catalog that has not promoted this unit is a *normal* environment, not a broken one, and the
 * map must come up with everything else intact. That case is a silent no-op by construction, which
 * is precisely how "the promotion never ran" and "the layer registration threw" become
 * indistinguishable from the outside, so it says so.
 */
function setupComplexLayers(
  mb: MapboxLayerApi,
  runtimeManifest: VectorTileRuntimeManifest,
  onComplexClick: OnPress,
): void {
  try {
    if (!runtimeManifest.publication_units.complex) {
      logMapLayerUnavailable("complex");
      return;
    }
    const registered = registerFoundationVectorRuntimeUnit(mb, runtimeManifest, "complex");
    if (registered.length > 0) {
      registerMapEditOverlayLayers(mb, "complex");
      registerComplexClick(mb, onComplexClick);
    }
  } catch (err) {
    logMapLayerFailure("complex-fill", err, { kind: "optional", source: "complex" });
  }
}

/**
 * Opens the complex panel for a click on the boundary fill, unless something more specific was hit.
 *
 * Exported because the precedence rule — not the registration — is the part worth testing, and a
 * live Naver GL bridge is not available to a unit test.
 */
export function registerComplexClick(mb: MapboxGLLike, onComplexClick: OnPress): void {
  if (typeof mb.on !== "function") return;
  const handler = (e: unknown) => {
    const evt = e as {
      point?: unknown;
      lngLat?: LngLat;
      features?: Array<{ id?: string | number; properties?: { complex_id?: string } }>;
    };
    if (aMoreSpecificLayerOwnsTheClick(mb, evt.point)) return;
    const feature = evt.features?.[0];
    // `properties.complex_id` first and `feature.id` as the fallback: `promoteId` is what puts the
    // value on `feature.id`, and a source registered without one carries no
    // `promoteId`, so only the property is guaranteed to be there.
    const id =
      feature?.properties?.complex_id ?? (typeof feature?.id === "string" ? feature.id : undefined);
    if (typeof id === "string" && id.length > 0) onComplexClick(id, evt.lngLat);
  };
  for (const layerId of fillsOf(mb, "complex")) mb.on("click", layerId, handler);
  // An edited complex is drawn from the edit overlay while its base polygon is hidden, so the same
  // click must work there too.
  if (mb.getLayer?.(mapEditOverlayFillLayerId("complex"))) {
    mb.on("click", mapEditOverlayFillLayerId("complex"), handler);
  }
}

/** How often an open map looks for new tiles, which are published a few times a day. */
const TILE_MANIFEST_POLL_INTERVAL_MS = 60_000;

/** How often customers' maps look for new admin edits (initial value). */
export const MAP_EDIT_OVERLAY_POLL_INTERVAL_MS = 30_000;

/**
 * Keeps the unit's edit overlay current. Returns the stop function, or nothing when the unit's
 * edit layers were never added (the base unit is not on the map).
 *
 * A failed read keeps the overlay last drawn: those edits are still pending and still true. Before
 * the first successful read the map shows the base tiles alone.
 */
export function startMapEditOverlay(
  mb: MapboxGLLike,
  unit: string,
  baseUrl: string = env.NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL,
  fetcher: typeof fetch = fetch,
): (() => void) | undefined {
  if (!mb.getLayer?.(mapEditOverlayFillLayerId(unit))) return undefined;
  return startFoundationVectorManifestPolling<MapEditOverlay>({
    intervalMs: MAP_EDIT_OVERLAY_POLL_INTERVAL_MS,
    fetchManifest: (signal, previous, etag) =>
      fetchMapEditOverlay(fetcher, baseUrl, unit, {
        signal,
        ...(previous ? { previous } : {}),
        ...(etag ? { etag } : {}),
      }),
    onManifest: (overlay) => {
      try {
        applyMapEditOverlay(mb, overlay);
      } catch (error) {
        logMapLayerFailure("map-edit-overlay-apply", error, { kind: "optional", source: unit });
      }
    },
    onError: (error) =>
      logMapLayerFailure("map-edit-overlay-poll", error, { kind: "optional", source: unit }),
  });
}

function aMoreSpecificLayerOwnsTheClick(mb: MapboxGLLike, point: unknown): boolean {
  const layers = COMPLEX_CLICK_YIELDS_TO_UNITS.flatMap((unit) =>
    foundationVectorUnitLayerIds(mb, unit, "fill"),
  );
  return anyDrawnAt(mb, point, layers) || standsAt(mb, point);
}

/** Whether something that stands on the ground, and opens by itself, is at a place of the map. */
const standsAt = (mb: MapboxGLLike, point: unknown): boolean =>
  anyDrawnAt(mb, point, PRESS_LAYER_IDS);

function anyDrawnAt(mb: MapboxGLLike, point: unknown, layerIds: readonly string[]): boolean {
  // No query API means no way to tell. Opening the panel is the failure that leaves the feature
  // working; staying silent is the one that looks like the layer is not clickable at all.
  if (typeof mb.queryRenderedFeatures !== "function" || point === undefined) return false;
  const present = layerIds.filter((layerId) => mb.getLayer?.(layerId));
  if (present.length === 0) return false;
  try {
    return mb.queryRenderedFeatures(point, { layers: present }).length > 0;
  } catch (err) {
    logMapLayerFailure("click-precedence", err, { kind: "optional", source: "map" });
    return false;
  }
}

/** Farther than this, in pixels, a press that moved is a drag. */
const DRAGGED = 5;
/**
 * Keeps the click a browser makes at the end of a drag from every layer: Naver's map hands it on, and the parcel under
 * the pointer opened whenever the map was moved.
 */
export function dropDrags(element: HTMLElement): () => void {
  let from: PointerEvent | undefined;
  const down = (e: PointerEvent) => {
    from = e;
  };
  const click = (e: MouseEvent) => {
    // One without a pointer, from the keyboard, has no place.
    if (!from || e.detail === 0) return;
    if (Math.hypot(e.clientX - from.clientX, e.clientY - from.clientY) > DRAGGED)
      e.stopPropagation();
  };
  element.addEventListener("pointerdown", down, true);
  element.addEventListener("click", click, true);
  return () => {
    element.removeEventListener("pointerdown", down, true);
    element.removeEventListener("click", click, true);
  };
}

/** Hands on what a press on a listing's tag or near its dot hit, and where. */
export function registerListingClick(
  mb: MapboxGLLike,
  onListingClick: (point: ListingPoint, at: LngLat | undefined) => void,
): void {
  // Asked once per press of the whole map: a listener per layer would hear a press on a tag beside a dot twice.
  const handler = (e: unknown) => {
    const { point, lngLat } = e as { point?: { x: number; y: number }; lngLat?: LngLat };
    const layers = LISTING_PRESS_LAYER_IDS.filter((id) => mb.getLayer?.(id));
    if (layers.length === 0) return;
    const hits = mb.queryRenderedFeatures?.(point, { layers }) ?? [];
    const hit = nearestListing(
      hits as Parameters<typeof nearestListing>[0],
      point,
      mb.project?.bind(mb),
    );
    if (hit) onListingClick(hit, lngLat);
  };
  (mb as { on?: (event: string, handler: (e: unknown) => void) => void }).on?.("click", handler);
}

/** What stands on the ground: a press on it is no press on the parcel or the complex under it. */
const PRESS_LAYER_IDS = [...LISTING_PRESS_LAYER_IDS, ...DEAL_PRESS_LAYER_IDS];

/** The hand over what a press opens. */
function pointAtListings(map: naver.maps.Map, mb: MapboxGLLike) {
  const over = new Set<string>();
  for (const id of PRESS_LAYER_IDS) {
    mb.on?.("mouseenter", id, () => {
      over.add(id);
      map.setCursor("pointer");
    });
    mb.on?.("mouseleave", id, () => {
      over.delete(id);
      if (over.size === 0) map.setCursor("");
    });
  }
}

/** A map whose drawing is lost this soon after it was built is not built again by itself: it would go on for ever. */
const LOST_TOO_SOON_MS = 10_000;

/**
 * Asks for a new map when this one's drawing is lost, once the page is seen. A browser takes the drawing from a page left
 * in the background, or when the graphics card starts over, and may give it back; Naver's map then shows pictures of the
 * ground and never our layers again.
 */
export function rebuildWhenLost(
  mb: MapboxGLLike,
  again: () => void,
  giveUp: () => void,
): () => void {
  const canvas = mb.getCanvas?.();
  const built = Date.now();
  const seen = () => {
    if (document.hidden) return;
    stop();
    if (Date.now() - built < LOST_TOO_SOON_MS) giveUp();
    else again();
  };
  const lost = () => {
    document.addEventListener("visibilitychange", seen);
    seen();
  };
  const stop = () => {
    canvas?.removeEventListener("webglcontextlost", lost);
    document.removeEventListener("visibilitychange", seen);
  };
  canvas?.addEventListener("webglcontextlost", lost);
  return stop;
}

async function loadFoundationPlatformVectorTileRuntimeManifest(): Promise<VectorTileRuntimeManifest | null> {
  return fetchVectorTileRuntimeManifest()
    .then((result) => result.manifest)
    .catch((err: unknown) => {
      logMapLayerFailure("vector-tile-runtime-manifest", err, {
        kind: "core",
        source: "foundation-platform",
      });
      return null;
    });
}

/**
 * Says that a publication unit had no source to register at all.
 *
 * Not a failure: an environment that has not promoted a unit is the state every environment starts
 * in. It is logged so that "nothing is published yet" reads differently from "registration threw"
 * and from "the tiles are empty", which otherwise all look the same — a map with no polygons on it.
 */
function logMapLayerUnavailable(unitName: string): void {
  console.info(
    "[ListingMap]",
    JSON.stringify({
      event: "map_layer_unavailable",
      unit: unitName,
      reason: "no_publication_unit_or_artifact",
    }),
  );
}

function logMapLayerFailure(
  layerId: string,
  err: unknown,
  ctx: { kind: "core" | "optional"; source: string },
): void {
  const message = err instanceof Error ? err.message : String(err);
  const payload = { event: "map_layer_register_failed", layerId, ...ctx, message };
  if (ctx.kind === "core") {
    console.error("[ListingMap]", JSON.stringify(payload));
  } else {
    console.info("[ListingMap]", JSON.stringify(payload));
  }
}

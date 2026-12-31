"use client";
import { useQuery } from "@tanstack/react-query";
import { type RefObject, useCallback, useEffect, useRef, useState } from "react";
import type { Fault } from "@/lib/fault-line";
import { reportFault } from "@/lib/faults";
import findMapWords from "@/lib/i18n/messages/find-map.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { type Find, type Spot, ZOOMS } from "@/lib/listings/address";
import { fetchListing, listingPanelKey, listingTilesUrl } from "@/lib/listings/platform";
import { changeFind } from "@/lib/listings/use-find";
import { listingWords } from "@/lib/listings/words";
import { bringToSight, fitToSight, inSight } from "@/lib/map/bring-to-sight";
import { PARCEL_ZOOM } from "@/lib/map/deal-prices";
import { dotsOf } from "@/lib/map/dots-of";
import { foundationVectorUnitLayerIds, markOpened } from "@/lib/map/foundation-vector-fill-layers";
import { LETTER_FONT } from "@/lib/map/lettering";
import { type TagWords, tagLetters } from "@/lib/map/listing-images";
import {
  faultOf,
  type LngLat,
  type MapboxGLLike,
  rebuildWhenLost,
  setupMapboxRuntime,
} from "@/lib/map/listing-map-runtime";
import {
  drawKept,
  drawListings,
  drawOpened,
  measureTags,
  tagsFrom,
} from "@/lib/map/listing-points";
import { useOpenedParcel, useOpenedRegion, usePressInSight } from "@/lib/map/use-opened-parcel";
import { loadNaverMaps } from "@/lib/naver-maps";
import { landOf } from "@/lib/panel/codec";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { FOCUS_ZOOM, useMapStore } from "@/stores/map";

const useTranslations = translationsFrom(findMapWords, listingWords);

/** Where a first visit starts: the capital region, whole. */
const START: Spot = { lat: 37.5665, lon: 126.978, zoom: 8 }; // public-repository-safety: reviewed-runtime-coordinate

/** The map once it is drawn: the program's own, and the drawing under it that holds our layers. */
export interface DrawnMap {
  readonly map: naver.maps.Map;
  readonly mapbox: MapboxGLLike;
}

interface Wanted {
  readonly mapKey: string;
  readonly find: Find;
  /** Whether the address says where the map stands: on the map's own screen, not under another page's panels. */
  readonly addressed: boolean;
  /** What a press on a listing's dot does. */
  readonly onListing: (id: string) => void;
  /** The listing to mark and keep in sight. */
  readonly marked: string | undefined;
  /** Makes a new map in place of this one, which can draw no longer. */
  readonly again: () => void;
}

type Box = readonly [west: number, south: number, east: number, north: number];

/** The box of the map no panel covers. */
function boxOf(map: naver.maps.Map, container: HTMLElement): Box {
  const { left, width, height } = inSight(container);
  const projection = map.getProjection();
  // A map drawn with pictures keeps its offsets from where a drag began: count from the corner it shows now.
  const shown = map.getBounds() as naver.maps.LatLngBounds;
  const corner = projection.fromCoordToOffset(new naver.maps.LatLng(shown.north(), shown.west()));
  const at = (x: number, y: number) =>
    projection.fromOffsetToCoord(new naver.maps.Point(corner.x + x, corner.y + y));
  const [low, high] = [at(left, height), at(left + width, 0)];
  return [low.x, low.y, high.x, high.y];
}

/** Four digits, some ten metres: a map a hair away asks the same question. */
const textOf = (box: Box) => box.map((edge) => edge.toFixed(4)).join(",");

/** Whether `box` still holds the middle of `now`. */
const holds = (box: Box | null, now: Box) => {
  if (!box) return false;
  const [x, y] = [(now[0] + now[2]) / 2, (now[1] + now[3]) / 2];
  return x > box[0] && x < box[2] && y > box[1] && y < box[3];
};

type At = Pick<Spot, "lat" | "lon">;
/** Some ten metres apart: the same place. */
const near = (one: At, other: At) =>
  Math.abs(one.lat - other.lat) + Math.abs(one.lon - other.lon) < 1e-4;

/** Tells the list what the map shows. Only a visitor's own move changes it: a panel that opens does not. */
export function followMap(
  map: naver.maps.Map,
  container: HTMLElement,
  quiet: RefObject<boolean>,
  start: Spot,
  addressed: RefObject<boolean>,
) {
  let box: Box | null = null;
  let stood = "";
  const settled = () => {
    const center = map.getCenter() as naver.maps.LatLng;
    const { clientWidth, clientHeight } = container;
    const stands = [center.y, center.x, map.getZoom(), clientWidth, clientHeight].join();
    // It may say so again where it stood: the one move of ours is not forgotten for that, nor taken for the visitor's.
    if (stands !== stood) {
      stood = stands;
      const now = boxOf(map, container);
      if (!quiet.current || !holds(box, now)) {
        box = now;
        useMapStore.setState({ box: textOf(now) });
      }
      quiet.current = false;
    }
    const spot = { lat: center.y, lon: center.x, zoom: map.getZoom() };
    const before = useMapStore.getState();
    if (spot.zoom === start.zoom && near(spot, start) && !before.spot) return;
    useMapStore.setState({ spot });
    if (addressed.current && !(before.me && near(spot, before.me))) changeFind({ spot });
  };
  // Not before the map first rests: until its drawing arrives it measures twice as wide and as high as it will show.
  const listener = naver.maps.Event.addListener(map, "idle", settled);
  // Naver empties `naver.maps` when it refuses the site.
  return () => naver.maps?.Event.removeListener(listener);
}

type Drawing = MapboxGLLike & {
  on?: (event: string, handler: () => void) => void;
};

/** Tells the list which complexes are drawn in the part of the map in sight. */
function followComplexes(mapbox: MapboxGLLike, container: HTMLElement) {
  let said = "";
  const settled = () => {
    const layers = foundationVectorUnitLayerIds(mapbox, "complex", "fill");
    if (layers.length === 0) return;
    const { left, width, height } = inSight(container);
    const drawn = mapbox.queryRenderedFeatures?.(
      [
        [left, 0],
        [left + width, height],
      ],
      { layers },
    ) as readonly { readonly properties?: { readonly complex_id?: string } }[] | undefined;
    const ids = new Set((drawn ?? []).flatMap(({ properties }) => properties?.complex_id ?? []));
    const complexes = [...ids].sort();
    if (said === String(complexes) && useMapStore.getState().complexes) return;
    said = String(complexes);
    useMapStore.setState({ complexes });
  };
  // The drawing says it is idle once every tile in sight is on it.
  (mapbox as Drawing).on?.("idle", settled);
  settled();
}

function useTagWords(): TagWords {
  const kind = useTranslations("listings.values.Category");
  const asked = useTranslations("find.map.tag");
  return {
    category: { factory: kind("factory"), warehouse: kind("warehouse"), land: kind("land") },
    price: { sale: asked("sale"), rent: asked("rent"), deposit: asked("deposit") },
  };
}

/** The one map of the screens: built once in `container`, it follows the address and the panels. */
export function useListingMap({ mapKey, find, addressed, onListing, marked, again }: Wanted) {
  const container = useRef<HTMLDivElement>(null);
  const mapRef = useRef<naver.maps.Map | null>(null);
  const [drawn, setDrawn] = useState<DrawnMap | null>(null);
  const [failed, setFailed] = useState<Fault | null>(null);
  const { stack, open } = usePanelStack();
  const mapbox = drawn?.mapbox ?? null;
  const focus = useMapStore((state) => state.focus);
  const picking = useMapStore((state) => state.picking);
  /** The map is being moved by us, not by the visitor. */
  const quiet = useRef(false);

  // The map is built once. What it calls changes with every address, and an effect keyed on it would tear the whole map
  // down on every press; these keep the latest within reach.
  const latest = { onListing, again, open, start: find.spot, words: useTagWords() };
  const now = useRef(latest);
  const onAddress = useRef(addressed);
  useEffect(() => {
    now.current = latest;
    onAddress.current = addressed;
  });

  // The listings the filters keep: the list's own question, as the map's tiles.
  const tilesUrl = listingTilesUrl(find.filters);
  useEffect(() => {
    if (mapbox) drawListings(mapbox, tilesUrl, now.current.words);
  }, [mapbox, tilesUrl]);

  // While a member looks through what they kept or offer, the map shows that alone.
  const kept = useMapStore((state) => state.kept);
  useEffect(() => {
    if (mapbox) drawKept(mapbox, kept?.listings ?? null);
  }, [mapbox, kept]);
  const pyeong = useMapStore((state) => state.pyeong);
  const keeps = kept !== null;
  // biome-ignore lint/correctness/useExhaustiveDependencies: the kept ones' layers are made with the first of them.
  useEffect(() => {
    if (mapbox) measureTags(mapbox, now.current.words, pyeong);
  }, [mapbox, pyeong, keeps]);
  // Seen from afar, the prices of the regions come before those of the listings.
  const priced = useMapStore((state) => state.layers.deals.kinds.length > 0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the kept ones' layers are made with the first of them.
  useEffect(() => {
    if (mapbox) tagsFrom(mapbox, priced ? PARCEL_ZOOM : 0);
  }, [mapbox, priced, keeps]);
  // Once, when all of it is read: from then on the map is the visitor's to move.
  const fitted = useRef(false);
  const beside = stack.entries.length > 0 || kept?.on !== undefined;
  useEffect(() => {
    if (!kept) fitted.current = false;
    if (!kept?.settled || fitted.current || !mapbox || !mapRef.current || !container.current)
      return;
    if (kept.listings.length === 0) return;
    fitted.current = true;
    if (beside) return;
    const points = kept.listings.map(({ at }) => at);
    fitToSight(mapRef.current, container.current, points, FOCUS_ZOOM);
  }, [mapbox, kept, beside]);
  const openedComplex = stack.entries.findLast(({ kind }) => kind === "complex")?.id;
  useEffect(() => {
    if (!mapbox) return;
    markOpened(mapbox, "complex", [...(kept?.complexes ?? []), openedComplex ?? []].flat());
  }, [mapbox, kept, openedComplex]);

  const bring = useCallback((at: { lat: number; lon: number }, zoom?: number) => {
    if (!mapRef.current || !container.current) return;
    if (bringToSight(mapRef.current, container.current, at, zoom)) quiet.current = true;
  }, []);

  // The marked listing's own read, its panel's.
  const read = useQuery({
    queryKey: listingPanelKey(marked ?? ""),
    queryFn: ({ signal }) => fetchListing(marked ?? "", signal),
    enabled: marked !== undefined,
    staleTime: 60_000,
  }).data;
  const dot =
    kept?.listings.find(({ id }) => id === kept.on) ?? (read ? dotsOf([read])[0] : undefined);
  const pointed = useMapStore((state) => state.pointed);
  const strong = [dot, pointed?.id !== dot?.id && pointed].filter(Boolean);
  const said = JSON.stringify(strong);
  // biome-ignore lint/correctness/useExhaustiveDependencies: it gives way among the kept ones too, once they are drawn.
  useEffect(
    () => (mapbox ? drawOpened(mapbox, JSON.parse(said)) : undefined),
    [mapbox, said, keeps],
  );
  const [lon, lat] = dot?.at ?? [];
  const depth = stack.entries.length;
  const linked = useRef(marked);
  // biome-ignore lint/correctness/useExhaustiveDependencies: another panel beside the listing's covers more of the map.
  useEffect(() => {
    if (!mapbox || lon === undefined || lat === undefined) return;
    // One a link opens is seen up close, unless the link or the visitor says where the map stands.
    const placed = now.current.start ?? useMapStore.getState().spot;
    bring({ lat, lon }, marked === linked.current && !placed ? FOCUS_ZOOM : undefined);
  }, [mapbox, marked, lon, lat, depth, bring]);

  const opened = landOf(stack);
  const pressedParcel = useOpenedParcel(
    picking?.pnus ?? (opened === undefined ? [] : [opened]),
    mapbox,
    bring,
  );
  // Before the press is forgotten.
  useOpenedRegion(stack.entries[0], mapbox, bring);
  usePressInSight(stack.entries.at(-1)?.id, bring);

  // What the search found moves the map to it.
  useEffect(() => {
    if (!focus || !mapRef.current) return;
    mapRef.current.morph(new naver.maps.LatLng(focus.lat, focus.lon), FOCUS_ZOOM);
  }, [focus]);

  useEffect(() => {
    let cancelled = false;
    const cleanups: Array<() => void> = [];
    const fail = (error: unknown) => {
      if (cancelled) return;
      // One failure, one report: what still waits for this map must not fail after it.
      cancelled = true;
      console.warn("[ListingMap] the map could not be built", error);
      const fault = faultOf(error, container.current);
      reportFault(fault, error);
      setFailed(fault);
      useMapStore.setState({ complexes: null });
      // A map without our layers still moves, and the list goes on following it.
      if (fault !== "map_failed") return;
      // Without a map the list is everywhere's, and a refused one, still there, no longer narrows it.
      for (const clean of cleanups.splice(0)) clean();
      mapRef.current = null;
      useMapStore.setState({ box: null });
    };
    // The program asks Naver whether this site may use it after the map is made, and calls this when it may not.
    Object.assign(window, {
      navermap_authFailure: () => fail(new Error("Naver refused the map's client id")),
    });

    const build = async () => {
      const letters = document.fonts.load(`12px ${LETTER_FONT}`, tagLetters(now.current.words));
      const program = await loadNaverMaps(mapKey);
      const box = container.current;
      if (cancelled || !box) return;
      // What is written on the map is drawn once and kept: not in another font while the page's is on its way.
      await letters.catch(() => []);
      if (cancelled) return;
      const start = now.current.start ?? useMapStore.getState().spot ?? START;
      const map = new program.maps.Map(box, {
        center: new program.maps.LatLng(start.lat, start.lon),
        zoom: start.zoom,
        minZoom: ZOOMS.least,
        maxZoom: ZOOMS.most,
        gl: true,
        zoomControl: false,
        mapTypeControl: false,
        // No data-source attribution on screen.
        mapDataControl: false,
        disableKineticPan: false,
      } as naver.maps.MapOptions);
      mapRef.current = map;
      // The program hears of the window's size only.
      const resized = new ResizeObserver(() => map.autoResize());
      resized.observe(box);
      cleanups.push(() => resized.disconnect());
      cleanups.push(followMap(map, box, quiet, start, onAddress));

      if (process.env.NODE_ENV !== "production") {
        (window as unknown as Record<string, unknown>).__listingMap = map;
      }

      const pressedAt = (id: string, at: LngLat | undefined) =>
        useMapStore.setState({ pressed: at ? { id, at: { lat: at.lat, lon: at.lng } } : null });
      /** The parcel pressed while an address is asked for goes to who asks. */
      const onParcel = (pnu: string) => {
        const { picking } = useMapStore.getState();
        if (picking) picking.onPick(pnu);
        else now.current.open({ kind: "parcel", id: pnu, view: "summary" });
      };
      await setupMapboxRuntime(
        map,
        cleanups,
        () => cancelled,
        (pnu, at) => {
          pressedParcel.current = pnu;
          pressedAt(pnu, at);
          onParcel(pnu);
        },
        ({ listingId, pnu }, at) => {
          if (listingId && !useMapStore.getState().picking) now.current.onListing(listingId);
          else if (pnu) onParcel(pnu);
          // Several parcels' listings in one dot: closer, they come apart.
          else if (at) map.morph(new program.maps.LatLng(at.lat, at.lng), map.getZoom() + 2);
        },
        (ready) => {
          followComplexes(ready, box);
          const lost = () => fail(new Error("the map lost its drawing again"));
          cleanups.push(rebuildWhenLost(ready, () => now.current.again(), lost));
          setDrawn({ map, mapbox: ready });
        },
        (id, at) => {
          if (useMapStore.getState().picking) return;
          pressedAt(id, at);
          now.current.open({ kind: "complex", id, view: "summary" });
        },
      );
    };
    build().catch(fail);
    return () => {
      cancelled = true;
      mapRef.current = null;
      setDrawn(null);
      for (const clean of cleanups) clean();
    };
  }, [mapKey, pressedParcel]);

  return { container, drawn, failed };
}

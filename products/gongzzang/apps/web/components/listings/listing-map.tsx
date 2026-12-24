"use client";
import { LoadFailed, SIDE_PANEL_ID } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useEffect, useRef, useState } from "react";
import { toCql2 } from "@/lib/listings/filters";
import { fetchListingFeature, fetchListingFeatures } from "@/lib/listings/platform";
import { foundationVectorFillLayerId } from "@/lib/map/foundation-vector-fill-layers";
import { type MapboxGLLike, setupMapboxRuntime } from "@/lib/map/listing-map-runtime";
import {
  LISTING_OPENED_SOURCE_ID,
  LISTING_POINT_SOURCE_ID,
  moveToSee,
} from "@/lib/map/listing-points";
import { loadNaverMaps } from "@/lib/naver-maps";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useListingsStore } from "@/stores/listings";
import { ZoningLayerToggle } from "./zoning-layer-toggle";

/** The map; one that could not be built is built anew, in a box of its own, when the visitor asks. */
export function ListingMap({ naverMapsClientId }: { naverMapsClientId: string }) {
  const [attempt, setAttempt] = useState(0);
  return (
    <OneListingMap
      key={attempt}
      naverMapsClientId={naverMapsClientId}
      again={() => setAttempt(attempt + 1)}
    />
  );
}

function OneListingMap({
  naverMapsClientId,
  again,
}: {
  naverMapsClientId: string;
  again: () => void;
}) {
  const t = useTranslations("map");
  const containerRef = useRef<HTMLDivElement>(null);
  const mapRef = useRef<naver.maps.Map | null>(null);
  const [mapboxInstance, setMapboxInstance] = useState<MapboxGLLike | null>(null);
  // The map's box `[west, south, east, north]`, set each time the map comes to rest.
  const [box, setBox] = useState<[number, number, number, number] | null>(null);
  const filters = useListingsStore((state) => state.filters);
  const mapFocus = useListingsStore((state) => state.mapFocus);
  const { stack, push: pushPanel } = usePanelStack();
  // The map-construction effect must not depend on pushPanel's identity: pushing a panel
  // changes the URL, the URL remakes pushPanel, and an effect keyed on it tears the whole
  // map down on every polygon click. The ref keeps the latest callback reachable while the
  // map is built exactly once.
  const pushPanelRef = useRef(pushPanel);
  useEffect(() => {
    pushPanelRef.current = pushPanel;
  }, [pushPanel]);

  // The listings the filter bar keeps, in the box: the list's own question, as GeoJSON. Keyed on
  // values: the map comes to rest again and again on the same box, and each must not refetch.
  const listings = useQuery({
    queryKey: ["platform-listing-features", toCql2(filters) ?? "", box?.join(",") ?? ""],
    queryFn: ({ signal }) => fetchListingFeatures(filters, box ?? [0, 0, 0, 0], signal),
    enabled: box !== null,
  });
  const points = listings.data;
  const [mapError, setMapError] = useState<unknown>(null);
  useEffect(() => {
    if (!mapboxInstance || !points) return;
    fill(mapboxInstance, LISTING_POINT_SOURCE_ID, points);
  }, [mapboxInstance, points]);

  // The listing whose panel is open: marked, and brought to where it is seen.
  const openedId = stack.entries.filter(({ kind }) => kind === "listing").at(-1)?.id;
  const inBox = points?.features.find(({ properties }) => properties.listing_id === openedId);
  const elsewhere = useQuery({
    queryKey: ["platform-listing-feature", openedId],
    queryFn: ({ signal }) => fetchListingFeature(openedId ?? "", signal),
    enabled: openedId !== undefined && points !== undefined && !inBox,
    staleTime: 60_000,
  });
  const opened = openedId === undefined ? undefined : (inBox ?? elsewhere.data);
  const [lon, lat] = opened?.geometry?.coordinates ?? [];
  const depth = stack.entries.length;
  useEffect(() => {
    if (!mapboxInstance) return;
    const features =
      lon === undefined
        ? []
        : [
            {
              type: "Feature",
              properties: {},
              geometry: { type: "Point", coordinates: [lon, lat] },
            },
          ];
    fill(mapboxInstance, LISTING_OPENED_SOURCE_ID, { type: "FeatureCollection", features });
  }, [mapboxInstance, lon, lat]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: another panel beside the listing's covers more of the map.
  useEffect(() => {
    const map = mapRef.current;
    const box = containerRef.current?.getBoundingClientRect();
    if (!mapboxInstance || !map || !box || lon === undefined || lat === undefined) return;
    const panel = document.getElementById(SIDE_PANEL_ID);
    const seen = Math.min(box.width, (panel?.offsetLeft ?? box.right) - box.left);
    const projection = map.getProjection();
    const move = moveToSee(
      projection.fromCoordToOffset(new naver.maps.LatLng(lat, lon)),
      seen,
      box.height,
    );
    if (!move) return;
    const middle = new naver.maps.Point(box.width / 2 + move.x, box.height / 2 + move.y);
    map.panTo(projection.fromOffsetToCoord(middle));
  }, [mapboxInstance, openedId, lon, lat, depth]);

  // A search result with no panel of its own (a region) moves the map to it.
  useEffect(() => {
    if (!mapFocus || !mapRef.current) return;
    mapRef.current.morph(new naver.maps.LatLng(mapFocus.lat, mapFocus.lon), 15);
  }, [mapFocus]);

  useEffect(() => {
    let cancelled = false;
    const cleanups: Array<() => void> = [];
    const failed = (e: unknown) => {
      if (cancelled) return;
      console.warn("[ListingMap] the map could not be built", e);
      setMapError(e);
    };
    // The program asks Naver whether this site may use it after the map is made, and calls this when it may not.
    Object.assign(window, {
      navermap_authFailure: () => failed(new Error("Naver refused the map's client id")),
    });

    const build = async () => {
      const naverNs = await loadNaverMaps(naverMapsClientId);
      if (cancelled || !containerRef.current) return;
      const map = new naverNs.maps.Map(containerRef.current, {
        center: new naverNs.maps.LatLng(37.5665, 126.978), // public-repository-safety: reviewed-runtime-coordinate
        zoom: 8,
        minZoom: 7,
        maxZoom: 21,
        gl: true,
        zoomControl: false,
        mapTypeControl: false,
        // No data-source attribution on screen.
        mapDataControl: false,
        disableKineticPan: false,
      } as naver.maps.MapOptions);
      mapRef.current = map;
      // The program hears of the window's size only: opening the filters over it makes the map's box smaller.
      const resized = new ResizeObserver(() => map.autoResize());
      resized.observe(containerRef.current);
      cleanups.push(() => resized.disconnect());
      const readBox = () => {
        const bounds = map.getBounds();
        const [min, max] = [bounds.getMin(), bounds.getMax()];
        setBox([min.x, min.y, max.x, max.y]);
      };
      const idle = naverNs.maps.Event.addListener(map, "idle", readBox);
      cleanups.push(() => naverNs.maps.Event.removeListener(idle));
      readBox();

      if (process.env.NODE_ENV !== "production") {
        (window as unknown as Record<string, unknown>).__listingMap = map;
      }

      await setupMapboxRuntime(
        map,
        cleanups,
        () => cancelled,
        (pnu) => pushPanelRef.current({ kind: "parcel", id: pnu, view: "summary" }),
        (listingId) => pushPanelRef.current({ kind: "listing", id: listingId, view: "summary" }),
        setMapboxInstance,
        (lakehouseComplexId) =>
          pushPanelRef.current({ kind: "complex", id: lakehouseComplexId, view: "summary" }),
      );
    };
    build().catch(failed);
    return () => {
      cancelled = true;
      setMapboxInstance(null);
      for (const fn of cleanups) fn();
    };
    // Built once: every callback the runtime needs goes through pushPanelRef above.
  }, [naverMapsClientId]);

  return (
    // `isolate`: the map's own stacking (the SDK's logo at z-index 100) stays inside the map, so a
    // panel laid over the page (z-50) is never under it.
    <div className="relative isolate h-full w-full">
      <div ref={containerRef} className="h-full w-full" />
      {mapboxInstance?.getLayer?.(foundationVectorFillLayerId("zoning")) ? (
        <ZoningLayerToggle mapbox={mapboxInstance} />
      ) : null}
      {mapError !== null || listings.isLoadingError ? (
        <div className="absolute inset-x-4 bottom-4 z-10 mx-auto max-w-md">
          {mapError !== null ? (
            <LoadFailed what={t("mapFailed")} error={mapError} retry={again} />
          ) : (
            <LoadFailed
              what={t("listingsFailed")}
              error={listings.error}
              retry={listings.refetch}
            />
          )}
        </div>
      ) : null}
    </div>
  );
}

function fill(mb: MapboxGLLike, sourceId: string, data: unknown) {
  (mb.getSource?.(sourceId) as { setData?: (data: unknown) => void } | undefined)?.setData?.(data);
}

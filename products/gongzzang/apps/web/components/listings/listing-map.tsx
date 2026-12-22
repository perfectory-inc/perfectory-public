"use client";
import { useEffect, useRef, useState } from "react";
import { listingTilesUrl } from "@/lib/listings/platform";
import { foundationVectorFillLayerId } from "@/lib/map/foundation-vector-fill-layers";
import { type MapboxGLLike, setupMapboxRuntime } from "@/lib/map/listing-map-runtime";
import { drawListings } from "@/lib/map/listing-points";
import { loadNaverMaps } from "@/lib/naver-maps";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useListingsStore } from "@/stores/listings";
import { ZoningLayerToggle } from "./zoning-layer-toggle";

export function ListingMap() {
  const containerRef = useRef<HTMLDivElement>(null);
  const mapRef = useRef<naver.maps.Map | null>(null);
  const [mapboxInstance, setMapboxInstance] = useState<MapboxGLLike | null>(null);
  const filters = useListingsStore((state) => state.filters);
  const mapFocus = useListingsStore((state) => state.mapFocus);
  const { push: pushPanel } = usePanelStack();
  // The map-construction effect must not depend on pushPanel's identity: pushing a panel
  // changes the URL, the URL remakes pushPanel, and an effect keyed on it tears the whole
  // map down on every polygon click. The ref keeps the latest callback reachable while the
  // map is built exactly once.
  const pushPanelRef = useRef(pushPanel);
  useEffect(() => {
    pushPanelRef.current = pushPanel;
  }, [pushPanel]);

  // The listings the filter bar keeps: the list's own question, as the map's tiles.
  const tilesUrl = listingTilesUrl(filters);
  useEffect(() => {
    if (mapboxInstance) drawListings(mapboxInstance, tilesUrl);
  }, [mapboxInstance, tilesUrl]);

  // A search result with no panel of its own (a region) moves the map to it.
  useEffect(() => {
    if (!mapFocus || !mapRef.current) return;
    mapRef.current.morph(new naver.maps.LatLng(mapFocus.lat, mapFocus.lon), 15);
  }, [mapFocus]);

  useEffect(() => {
    let cancelled = false;
    const cleanups: Array<() => void> = [];

    loadNaverMaps().then((naverNs) => {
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

      if (process.env.NODE_ENV !== "production") {
        (window as unknown as Record<string, unknown>).__listingMap = map;
      }

      setupMapboxRuntime(
        map,
        cleanups,
        () => cancelled,
        (pnu) => pushPanelRef.current({ kind: "parcel", id: pnu, view: "summary" }),
        ({ listingId, pnu, at }) => {
          if (listingId) pushPanelRef.current({ kind: "listing", id: listingId, view: "summary" });
          else if (pnu) pushPanelRef.current({ kind: "parcel", id: pnu, view: "listings" });
          else if (at) map.morph(new naverNs.maps.LatLng(at.lat, at.lng), map.getZoom() + 2);
        },
        setMapboxInstance,
        (lakehouseComplexId) =>
          pushPanelRef.current({ kind: "complex", id: lakehouseComplexId, view: "summary" }),
      ).catch((e: unknown) => {
        if (!cancelled) {
          console.warn(
            "[ListingMap] mapbox-gl bridge unavailable; vector layers disabled",
            e instanceof Error ? e.message : String(e),
          );
        }
      });
    });
    return () => {
      cancelled = true;
      setMapboxInstance(null);
      for (const fn of cleanups) fn();
    };
    // Built once: every callback the runtime needs goes through pushPanelRef above.
  }, []);

  return (
    // `isolate`: the map's own stacking (the SDK's logo at z-index 100) stays inside the map, so a
    // panel laid over the page (z-50) is never under it.
    <div className="relative isolate h-full w-full">
      <div ref={containerRef} className="h-full w-full" />
      {mapboxInstance?.getLayer?.(foundationVectorFillLayerId("zoning")) ? (
        <ZoningLayerToggle mapbox={mapboxInstance} />
      ) : null}
    </div>
  );
}

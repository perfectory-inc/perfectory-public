import { listingMarkerExactZoom, listingMarkerTileZoom } from "@gongzzang/api-types";

// The listing marker zooms are the tile API's own (published in its OpenAPI document): markers
// render in the band where a tile carries one marker per listing; deltas cover every zoom the API serves.
export const LISTING_MARKER_RENDER_MIN_ZOOM = listingMarkerExactZoom.minimum;
export const LISTING_MARKER_RENDER_MAX_ZOOM = listingMarkerExactZoom.maximum;
export const LISTING_MARKER_DELTA_MIN_ZOOM = listingMarkerTileZoom.minimum;

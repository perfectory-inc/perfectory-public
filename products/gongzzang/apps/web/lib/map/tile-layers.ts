import type { components } from "@/lib/api/foundation-data.generated";
import { publicRead, ReadError } from "@/lib/http/public-read";
import { env } from "@/lib/public-env";

/** One layer the platform draws on the map: where its tiles are, and at which zooms it has some and is seen. */
export type TileLayer = components["schemas"]["MapLayer"] & { readonly tiles: string };

/** The layers in service, by their names. One that was not drawn yet is not among them. */
export type TileLayers = Readonly<Record<string, TileLayer>>;

/**
 * The layers in service now. The address of a layer's tiles names what they are made of: it is another one once the map
 * was drawn anew, and the tiles of the one before are gone a day later.
 */
export async function fetchTileLayers(signal?: AbortSignal): Promise<TileLayers> {
  const base = env.NEXT_PUBLIC_PLATFORM_API_BASE_URL;
  const response = await publicRead(`${base}/v1/maps`, {
    signal,
    headers: { accept: "application/json" },
  });
  if (!response.ok) throw new ReadError("/v1/maps", response.status);
  const { maps }: components["schemas"]["ServedMaps"] = await response.json();
  return Object.fromEntries(
    Object.values(maps).flatMap(({ tiles, layers }) =>
      Object.entries(layers).map(([name, layer]) => [name, { ...layer, tiles: base + tiles }]),
    ),
  );
}

import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PLACE, PNU, parcel } from "@/tests/parcels";
import { stopsWith } from "@/tests/stops";
import { parcelQuery, unitPricesQuery, unitsQuery } from "./parcel";

const client = () => new QueryClient({ defaultOptions: { queries: { retry: false } } });
const answer = (body: unknown, status = 200) => {
  const fetch = vi.fn(async () => Response.json(body, { status }));
  vi.stubGlobal("fetch", fetch);
  return fetch;
};
afterEach(() => vi.unstubAllGlobals());

describe("what is asked of a parcel", () => {
  it("is asked once, by whichever of its names it is called", async () => {
    const fetch = answer(parcel());
    const from = client();
    for (const name of [PNU, PLACE]) {
      expect((await from.fetchQuery(parcelQuery(name)))?.pnu).toBe(PNU);
    }
    expect(fetch).toHaveBeenCalledOnce();
  });

  it("keeps the one standing in another's stead as itself under its own name", async () => {
    const before = { place_id: "ended", pnu: "9999900000100440000" };
    answer(parcel({}, { instead_of: before }));
    const from = client();
    expect(await from.fetchQuery(parcelQuery(before.pnu))).toHaveProperty("instead_of");
    expect(from.getQueryData(parcelQuery(PLACE).queryKey)).not.toHaveProperty("instead_of");
  });

  it("is null of a parcel nobody knows, and a failure of one that could not be read", async () => {
    answer({}, 404);
    expect(await client().fetchQuery(parcelQuery(PNU))).toBeNull();
    expect(await client().fetchQuery(unitsQuery(PNU))).toEqual([]);
    expect(await client().fetchQuery(unitPricesQuery(PNU, "99999-1"))).toEqual(new Map());
    answer({}, 400);
    await expect(client().fetchQuery(parcelQuery(PNU))).rejects.toThrow();
  });

  it("stops when nobody waits for it any more", async () => {
    const fetch = answer(parcel());
    const caller = new AbortController();
    const { queryFn } = parcelQuery(PNU);
    await (queryFn as (of: object) => Promise<unknown>)({
      client: client(),
      signal: caller.signal,
    });
    expect(fetch).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ signal: stopsWith(caller) }),
    );
  });
});

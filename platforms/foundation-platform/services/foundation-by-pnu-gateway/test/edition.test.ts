import { createHash } from "node:crypto";
import { gunzipSync } from "node:zlib";

import { editionPolicy } from "@perfectory/edge-worker/edition";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";
import { fetchByPnu, forgetPlans } from "../src/index";
import { packPolicy } from "../src/lane";
import { forgetPacks, packKey, parseSectionPacks } from "../src/packs";
import { keyOf, parcelManifest, placeOf, placesKey, placesPack, writePack } from "./places";

// The edition file (contract serving_edition) as the building Worker reads it: which list each lane answers from, and
// when. The clock is a test's own, so a hold passes at once.
const BUILDING = connectionContract.building_by_pnu_gateway;
const PARCEL = connectionContract.parcel_by_pnu_gateway;
const FILE = editionPolicy.object_key;
const DONG = "9999900000";
const PNU = `${DONG}100000000`;
/// The parcel whose place PNU's number names in the next edition.
const OTHER = `${DONG}100010000`;
const NEXT = { building: "next/building/manifest.json", parcel: "next/parcel/manifest.json" };
const NAMED = {
  [`${editionPolicy.files.documents}building`]: NEXT.building,
  [`${editionPolicy.files.documents}parcel`]: NEXT.parcel,
};
const documents = (generation: number) => packKey({ name: "documents", generation }, null, DONG);
const pack = (pnu: string, said: string) => writePack([{ key: keyOf(pnu), pages: [JSON.stringify({ said })] }], { unit: DONG });

/// The building lane's list of one generation of its documents.
function list(generation: number, format = packPolicy.format_version): string {
  const schema = "foundation-platform.building_by_pnu_profile.v4";
  return JSON.stringify({
    schema_version: 2,
    unit: "building-by-pnu",
    base_generation: 1,
    pnu_prefix_length: 5,
    patches: [],
    section_packs: {
      schema_version: packPolicy.manifest_section_packs_schema_version,
      format_version: format,
      unit_prefix_length: packPolicy.unit_prefix_length,
      document_schema_version: schema,
      sections: [{ name: "documents", generation, patch_floor: 0 }],
      patches: [],
    },
  });
}

const edition = (name: string, files: object = NAMED, over: object = {}) =>
  JSON.stringify({ schema_version: editionPolicy.schema_version, edition: name, files, ...over });

let objects: Map<string, string | Uint8Array>;
let asked: string[];
let down: boolean;

const bucket = {
  async get(key: string, options?: { range?: Headers | { offset: number; length: number } }) {
    asked.push(key);
    if (down && key === FILE) throw new Error("synthetic R2 failure");
    const stored = objects.get(key);
    if (stored === undefined) return null;
    const bytes = typeof stored === "string" ? new TextEncoder().encode(stored) : stored;
    const range = options?.range;
    const part = range === undefined || range instanceof Headers ? bytes : bytes.slice(range.offset, range.offset + range.length);
    return Object.assign(new Response(part), { size: bytes.length, etag: createHash("md5").update(bytes).digest("hex") });
  },
};

/// The colo's cache, which keeps an answer for its max-age.
function colo() {
  const kept = new Map<string, { answer: Response; until: number }>();
  return {
    match: async (key: string) => {
      const found = kept.get(key);
      return found !== undefined && Date.now() < found.until ? found.answer.clone() : undefined;
    },
    put: async (key: string, answer: Response) => {
      const age = Number(/max-age=(\d+)/.exec(answer.headers.get("Cache-Control") ?? "")?.[1] ?? 0);
      kept.set(key, { answer, until: Date.now() + age * 1000 });
    },
  };
}

async function ask(path: string, init: RequestInit = {}): Promise<Response> {
  const left: Promise<unknown>[] = [];
  const answer = await fetchByPnu(
    new Request(`https://buildings.example.test${path}`, init),
    { [BUILDING.r2_binding]: bucket as unknown as Pick<R2Bucket, "get">, [BUILDING.allowed_origins_binding]: "" },
    { waitUntil: (work: Promise<unknown>) => left.push(work) } as unknown as ExecutionContext,
  );
  await Promise.all(left);
  return answer;
}

/// What the building lane says of PNU, and of which edition.
async function said(headers: Record<string, string> = {}, pnu = PNU) {
  const answer = await ask(`${BUILDING.request_path.prefix}${pnu}`, { headers });
  const body = new Uint8Array(await answer.arrayBuffer());
  return {
    edition: answer.headers.get(editionPolicy.header),
    status: answer.status,
    said: answer.status === 200 ? (JSON.parse(gunzipSync(body).toString()) as { said: string }).said : null,
    tag: answer.headers.get("ETag"),
  };
}

const pass = (milliseconds: number) => vi.setSystemTime(Date.now() + milliseconds);
const held = editionPolicy.hold_seconds * 1000;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.stubGlobal("caches", { default: colo() });
  vi.spyOn(console, "log").mockImplementation(() => undefined);
  forgetPlans();
  forgetPacks();
  asked = [];
  down = false;
  objects = new Map<string, string | Uint8Array>([
    [PARCEL.object_key.manifest_object, parcelManifest()],
    [placesKey(DONG), placesPack([PNU])],
    [BUILDING.object_key.manifest_object, list(1)],
    [documents(1), pack(PNU, "today")],
    // The next edition: PNU's number is another place's there.
    [NEXT.parcel, parcelManifest().replaceAll('"generation":1', '"generation":2')],
    [placesKey(DONG).replace("/g1/", "/g2/"), placesPack([PNU], { [PNU]: placeOf(OTHER) })],
    [NEXT.building, list(2)],
    [documents(2), pack(OTHER, "next")],
  ]);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("without a file every list is where it was, and the file is asked for once in its hold by the whole colo", async () => {
  expect(await said()).toMatchObject({ edition: null, status: 200, said: "today" });
  forgetPlans();
  expect(await said()).toMatchObject({ edition: null, said: "today" });
  expect(asked.filter((key) => key === FILE)).toHaveLength(1);
});

it("every list of a request is the edition's, the index of places too, from the first request after the hold", async () => {
  await said();
  objects.set(FILE, edition("209911-1"));
  pass(held - 1);
  expect(await said()).toMatchObject({ edition: null, said: "today" });
  pass(1);
  expect(await said()).toMatchObject({ edition: "209911-1", status: 200, said: "next" });
});

it("a lane the file does not name reads its list where it was", async () => {
  objects.set(FILE, edition("209911-1", { tiles: "elsewhere.json" }));
  expect(await said()).toMatchObject({ edition: "209911-1", status: 200, said: "today" });
});

it("the last edition read stays while the file is gone, is none this Worker reads, or R2 does not answer", async () => {
  objects.set(FILE, edition("209911-1"));
  await said();
  const unreadable = [
    undefined,
    "{",
    "[]",
    edition("209912-1", NAMED, { schema_version: 2 }),
    edition("209912-1\n"),
    edition("209912-1", { tiles: 1 }),
  ];
  for (const file of unreadable) {
    if (file === undefined) objects.delete(FILE);
    else objects.set(FILE, file);
    pass(held);
    // Another isolate, which knows the last edition from the colo's copy alone.
    forgetPlans();
    expect(await said(), String(file)).toMatchObject({ edition: "209911-1", said: "next" });
  }
  objects.set(FILE, edition("209912-1"));
  down = true;
  pass(held);
  expect(await said()).toMatchObject({ edition: "209911-1", said: "next" });
  down = false;
  pass(held);
  expect(await said()).toMatchObject({ edition: "209912-1", said: "next" });
});

it("every answer of an edition says its name, and a tag is of one edition", async () => {
  objects.set(FILE, edition("209911-1"));
  const { tag } = await said();
  expect(await said({ "If-None-Match": tag ?? "" })).toMatchObject({ edition: "209911-1", status: 304 });
  expect(await said({}, `${DONG}100020000`)).toMatchObject({ edition: "209911-1", status: 404 });
  // The same documents in the next edition: a cache holding the last one's answer is given the new name.
  objects.set(FILE, edition("209912-1"));
  pass(held);
  expect(await said({ "If-None-Match": tag ?? "" })).toMatchObject({ edition: "209912-1", status: 200, said: "next" });
  objects.delete(NEXT.building);
  pass(held);
  expect(await said()).toMatchObject({ edition: "209912-1", status: 503 });
});

it("a list published ahead of this Worker is served as it was before, from beside it", async () => {
  objects.set(FILE, edition("209911-1"));
  objects.set(NEXT.building, list(1, 99));
  objects.set(NEXT.building.replace("manifest.json", "before-change.json"), list(2));
  expect(await said()).toMatchObject({ edition: "209911-1", said: "next" });
});

it("two lists that end in one patch and differ in another are two states", () => {
  const of = (patches: number[]) => {
    const block = (JSON.parse(list(1)) as { section_packs: object }).section_packs;
    return parseSectionPacks({ ...block, patches: patches.map((patch) => ({ patch, units: [DONG] })) }, 64)?.fingerprint;
  };
  expect(of([3, 1])).not.toBe(of([3, 2, 1]));
  expect(of([3, 1])).toBe(of([3, 1]));
});

it("the file is public as it is held, and that it cannot be read is not said as that there is none", async () => {
  const path = editionPolicy.request_path;
  down = true;
  expect((await ask(path)).status).toBe(503);
  // The documents do not wait for it: their lists are where they always were.
  expect(await said()).toMatchObject({ edition: null, status: 200, said: "today" });
  down = false;
  expect((await ask(path)).status).toBe(404);
  const file = edition("209911-1");
  objects.set(FILE, file);
  pass(held);
  const answer = await ask(path);
  expect([answer.status, answer.headers.get("Cache-Control"), await answer.text()]).toEqual([200, "no-store", file]);
  expect((await ask(path, { method: "POST" })).status).toBe(405);
  expect((await ask(`${path}?a=1`)).status).toBe(404);
});

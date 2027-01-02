import { gunzipSync } from "node:zlib";

import { afterEach, beforeEach, expect, it, vi } from "vitest";
import connectionContract from "../../../../config/r2-connections.contract.json";
import { closedPolicy } from "../src/closed";
import { fetchByPnu, forgetPlans } from "../src/index";
import { LANES, packPolicy, type ServedLane } from "../src/lane";
import { forgetPacks, packKey } from "../src/packs";
import { subjectOfLane } from "../src/schemas";
import { colo, fakeBucket } from "./fakes";
import { keyOf, parcelManifest, placeOf, placesKey, placesPack, writePack } from "./places";

// The closed file (contract public_closing) as the parcel Worker reads it: what it stops, from when, and what opens a
// place again. The clock is a test's own, so a hold passes at once.
const PARCEL = connectionContract.parcel_by_pnu_gateway;
const FILE = closedPolicy.object_key;
const GENERATION = 999;
const DONG = "9999900000";
const [PNU, OTHER, OLD] = [`${DONG}100000000`, `${DONG}100010000`, `${DONG}100020000`];
const HASH = "a".repeat(64);
const MEDIA = `media/document/sha256/${HASH}.pdf`;

function laneNamed(name: string): ServedLane {
  const lane = LANES.find((each) => each.name === name);
  if (lane === undefined) throw new Error(`the parcel Worker serves no ${name}`);
  return lane;
}
const AUCTION = laneNamed("parcel-court-auction");
const ENERGY = laneNamed("parcel-energy");

/// A lane's list, whose bake left out every case closed up to `closedRevision`.
const list = (lane: ServedLane, closedRevision?: number) =>
  JSON.stringify({
    schema_version: 2,
    unit: lane.unit,
    base_generation: 1,
    pnu_prefix_length: 5,
    patches: [],
    section_packs: {
      ...(closedRevision === undefined ? {} : { closed_revision: closedRevision }),
      schema_version: packPolicy.manifest_section_packs_schema_version,
      format_version: packPolicy.format_version,
      unit_prefix_length: packPolicy.unit_prefix_length,
      document_schema_version: [...(subjectOfLane(lane.name)?.strings ?? ["synthetic.v1"])][0],
      sections: [{ name: "documents", generation: GENERATION, patch_floor: 0 }],
      patches: [],
    },
  });

const closing = (over: object, revision = 1) =>
  JSON.stringify({ schema_version: closedPolicy.schema_version, revision, files: [], lanes: [], documents: {}, case_documents: {}, ...over });

let objects: Map<string, string | Uint8Array>;
let asked: string[];
let down: Set<string>;

async function ask(path: string, method = "GET"): Promise<Response> {
  const left: Promise<unknown>[] = [];
  const answer = await fetchByPnu(
    new Request(`https://parcels.example.test${path}`, { method }),
    { [PARCEL.r2_binding]: fakeBucket(objects, asked, down), [PARCEL.allowed_origins_binding]: "" },
    { waitUntil: (work: Promise<unknown>) => left.push(work) } as unknown as ExecutionContext,
  );
  await Promise.all(left);
  return answer;
}

const status = async (pnu: string, lane = AUCTION) => (await ask(`${lane.prefix}${pnu}`)).status;
const pass = (milliseconds: number) => vi.setSystemTime(Date.now() + milliseconds);
const held = closedPolicy.hold_seconds * 1000;

/// The file as written now, once every Worker asked it again.
function write(text: string | null): void {
  if (text === null) objects.delete(FILE);
  else objects.set(FILE, text);
  pass(held);
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.stubGlobal("caches", { default: colo() });
  vi.spyOn(console, "log").mockImplementation(() => undefined);
  forgetPlans();
  forgetPacks();
  asked = [];
  down = new Set();
  const documents = writePack(
    [PNU, OTHER].map((pnu) => ({ key: keyOf(pnu), pages: [JSON.stringify({ said: pnu })] })),
    { unit: DONG },
  );
  objects = new Map<string, string | Uint8Array>([
    [PARCEL.object_key.manifest_object, parcelManifest()],
    // OLD is the number PNU's place had before.
    [placesKey(DONG), placesPack([PNU, OTHER, OLD], { [OLD]: placeOf(PNU) })],
    [MEDIA, "%PDF"],
  ]);
  for (const lane of [AUCTION, ENERGY]) {
    objects.set(lane.manifestObject, list(lane));
    objects.set(packKey({ name: "documents", generation: GENERATION }, null, DONG, lane.packRoot), documents);
  }
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("without a file nothing is closed, and the whole colo asks for it once in its hold", async () => {
  const answer = await ask(`${AUCTION.prefix}${PNU}`);
  expect(answer.status).toBe(200);
  expect(JSON.parse(gunzipSync(new Uint8Array(await answer.arrayBuffer())).toString())).toEqual({ said: PNU });
  forgetPlans();
  expect([await status(PNU), (await ask(`/${MEDIA}`)).status]).toEqual([200, 200]);
  expect(asked.filter((key) => key === FILE)).toHaveLength(1);
});

it("a closed place's document is under none of its numbers, whatever copies were made before, and no other's is closed", async () => {
  expect([await status(PNU), await status(OLD)]).toEqual([200, 200]);
  write(closing({ documents: { [AUCTION.name]: [placeOf(PNU)] } }));
  for (const pnu of [PNU, OLD]) {
    const answer = await ask(`${AUCTION.prefix}${pnu}`);
    expect([answer.status, answer.headers.get("Cache-Control"), await answer.text()]).toEqual([403, "no-store", ""]);
  }
  expect([await status(OTHER), await status(PNU, ENERGY)]).toEqual([200, 200]);
  // Asked twice: the copy the first answer made is of the closed state too.
  expect(await status(OTHER)).toBe(200);
  write(closing({}, 2));
  expect(await status(PNU)).toBe(200);
});

it("a place a case closed opens with the bake that left the case out, and closes with a step back before it", async () => {
  write(closing({ case_documents: { [AUCTION.name]: { [placeOf(PNU)]: 5 } } }, 7));
  expect(await status(PNU)).toBe(403);
  for (const [leftOut, expected] of [[4, 403], [5, 200], [undefined, 403], [7, 200]] as const) {
    objects.set(AUCTION.manifestObject, list(AUCTION, leftOut));
    pass(held);
    expect([leftOut, await status(PNU)]).toEqual([leftOut, expected]);
  }
  // Closed by name, no bake opens it.
  write(closing({ documents: { [AUCTION.name]: [placeOf(PNU)] } }, 8));
  objects.set(AUCTION.manifestObject, list(AUCTION, 9));
  pass(held);
  expect(await status(PNU)).toBe(403);
});

it("a sale's document that says a whole resident number is not served, a masked one or a firm's number is", async () => {
  const say = (lane: ServedLane, said: string) => {
    const pack = writePack([{ key: keyOf(PNU), pages: [JSON.stringify({ said })] }, { key: keyOf(OTHER), pages: ["{}"] }], { unit: DONG });
    objects.set(packKey({ name: "documents", generation: GENERATION }, null, DONG, lane.packRoot), pack);
    forgetPacks();
    vi.stubGlobal("caches", { default: colo() });
  };
  const born = "990101";
  for (const [said, expected] of [
    [`홍길동(${born}-1${"9".repeat(6)})`, 403],
    [`${born}\n- 2${"9".repeat(6)}`, 403],
    [`${born} 3${"9".repeat(6)}`, 403],
    [`９９０１０１－1${"9".repeat(6)}`, 403],
    [`999911-0${"9".repeat(6)} ${born}-1${"9".repeat(6)}`, 403],
    [`~010101-3${"9".repeat(6)}`, 403],
    [`9999-${born}-1${"9".repeat(6)}`, 403],
    [`${born}) 1${"9".repeat(6)}`, 403],
    [`${born}-1******`, 200],
    [`${born}-1`, 200],
    [`법인등록번호 999911-0${"9".repeat(6)}`, 200],
    [`${"a".repeat(51)}${born}1${"9".repeat(6)}`, 200],
  ] as const) {
    say(AUCTION, said);
    expect([said, await status(PNU), await status(PNU), await status(OTHER)]).toEqual([said, expected, expected, 200]);
  }
  say(ENERGY, `${born}-1${"9".repeat(6)}`);
  expect(await status(PNU, ENERGY)).toBe(200);
});

it("a closed lane answers 403 for every parcel and leaves the others", async () => {
  write(closing({ lanes: [ENERGY.name] }));
  expect([await status(PNU, ENERGY), await status(OTHER, ENERGY), await status(PNU)]).toEqual([403, 403, 200]);
});

it("a closed file is a 404 that no cache keeps, before the edge's own copy of it", async () => {
  expect((await ask(`/${MEDIA}`)).status).toBe(200);
  write(closing({ files: [HASH] }));
  for (const method of ["GET", "HEAD"]) {
    const answer = await ask(`/${MEDIA}`, method);
    expect([answer.status, answer.headers.get("Cache-Control")]).toEqual([404, "no-store"]);
  }
});

it("the last file read stays while it is gone, cannot be read or is none this Worker reads", async () => {
  write(closing({ files: [HASH], documents: { [AUCTION.name]: [placeOf(PNU)] } }));
  expect(await status(PNU)).toBe(403);
  const unread = [
    null,
    "{",
    "[]",
    closing({ schema_version: 2 }),
    closing({ files: "x" }),
    closing({ lanes: [1] }),
    closing({ documents: [] }),
    closing({ case_documents: { [AUCTION.name]: { [placeOf(PNU)]: "5" } } }),
    closing({}, 1.5),
  ];
  for (const text of unread) {
    write(text);
    // Another isolate, which knows the last file from the colo's copy alone.
    forgetPlans();
    expect([text, await status(PNU), (await ask(`/${MEDIA}`)).status]).toEqual([text, 403, 404]);
  }
});

it("where it was never read and cannot be, what names people waits and every other lane is served", async () => {
  down.add(FILE);
  expect([await status(PNU), (await ask(`/${MEDIA}`)).status, await status(PNU, ENERGY)]).toEqual([503, 503, 200]);
  down.clear();
  expect([await status(PNU), (await ask(`/${MEDIA}`)).status]).toEqual([200, 200]);
});

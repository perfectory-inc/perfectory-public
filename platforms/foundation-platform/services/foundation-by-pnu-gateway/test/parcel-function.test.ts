import { createHash } from "node:crypto";
import { gunzipSync } from "node:zlib";

import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";
import { closedPolicy } from "../src/closed";
import { fetchByPnu, forgetPlans } from "../src/index";
import { LANES, packPolicy, type ServedLane } from "../src/lane";
import { forgetPacks, packKey } from "../src/packs";
import { subjectOfLane } from "../src/schemas";
import { colo, fakeBucket } from "./fakes";
import { keyOf, parcelManifest, placeOf, placesKey, placesPack, writePack } from "./places";

// The function the front asks instead of the Workers, as the deployment builds it (scripts/build-function.mjs), over a
// store that answers as S3 does: what it answers is what the Worker answers from the same files.
const GATEWAY = connectionContract.parcel_by_pnu_gateway;
const DONG = "9999900000";
const [PNU, OTHER, UNKNOWN] = [`${DONG}100000000`, `${DONG}100010000`, `${DONG}100020000`];
const ORIGIN = connectionContract.browser_origins.origins[0] ?? "";
const [PARCEL, ENERGY] = ["parcel", "parcel-energy"].map((name) => LANES.find((lane) => lane.name === name)) as [
  ServedLane,
  ServedLane,
];

type Handler = (event: unknown) => Promise<{ statusCode: number; headers: Record<string, string>; body: string }>;
let handler: Handler;
let objects: Map<string, string | Uint8Array>;
let down: Set<string>;
let signed: string[];

/// S3 over `objects`: a whole file or its range, 404 for a file that is not there, and what each request was signed for.
async function store(input: string | URL | Request): Promise<Response> {
  const request = new Request(input);
  const key = decodeURIComponent(new URL(request.url).pathname.slice(1));
  signed.push(`${new URL(request.url).host} ${/Credential=([^,]+)/.exec(request.headers.get("Authorization") ?? "")?.[1]}`);
  if (down.has(key)) return new Response("<Error/>", { status: 503 });
  const stored = objects.get(key);
  if (stored === undefined) return new Response("<Error/>", { status: 404 });
  const bytes = typeof stored === "string" ? new TextEncoder().encode(stored) : stored;
  const headers = { ETag: `"${createHash("md5").update(bytes).digest("hex")}"` };
  const range = /^bytes=(\d+)-(\d+)$/.exec(request.headers.get("Range") ?? "");
  if (range === null) return new Response(bytes, { headers: { ...headers, "Content-Length": String(bytes.length) } });
  const part = bytes.slice(Number(range[1]), Number(range[2]) + 1);
  const at = `bytes ${range[1]}-${Number(range[1]) + part.length - 1}/${bytes.length}`;
  return new Response(part, { status: 206, headers: { ...headers, "Content-Range": at } });
}

/// What the function answers, as a client reads it: its bytes, and its headers but the length, which the address writes.
async function function_(path: string, method = "GET", headers: Record<string, string> = { "accept-encoding": "gzip" }) {
  const [rawPath = "", rawQueryString = ""] = path.split("?");
  const answer = await handler({ version: "2.0", rawPath, rawQueryString, headers, requestContext: { http: { method } } });
  expect(answer.headers).not.toHaveProperty("content-length");
  return { status: answer.statusCode, headers: answer.headers, body: Buffer.from(answer.body, "base64") };
}

async function worker(path: string, method = "GET", headers: Record<string, string> = { "accept-encoding": "gzip" }) {
  const answer = await fetchByPnu(
    new Request(`https://parcels.example.test${path}`, { method, headers }),
    {
      [GATEWAY.r2_binding]: fakeBucket(objects, [], down),
      [GATEWAY.allowed_origins_binding]: connectionContract.browser_origins.origins.join(","),
    },
    { waitUntil: () => undefined } as unknown as ExecutionContext,
  );
  const { "content-length": _, ...rest } = Object.fromEntries(answer.headers);
  return { status: answer.status, headers: rest, body: Buffer.from(await answer.arrayBuffer()) };
}

const nothingClosed = { schema_version: closedPolicy.schema_version, revision: 0, files: [], lanes: [], documents: {}, case_documents: {} };
const say = (over: object) => objects.set(closedPolicy.object_key, JSON.stringify({ ...nothingClosed, ...over }));

beforeAll(async () => {
  Object.assign(process.env, { AWS_ACCESS_KEY_ID: "synthetic", AWS_SECRET_ACCESS_KEY: "synthetic", AWS_REGION: "ap-northeast-2", WORK_BUCKET: "synthetic-work" });
  const { buildFunction } = await import("../scripts/build-function.mjs");
  await buildFunction();
});

beforeEach(async () => {
  [objects, down, signed] = [new Map(), new Set(), []];
  vi.stubGlobal("fetch", store);
  // A new instance: the bundle's module is run again.
  ({ handler } = await import(`${new URL("../dist/index.mjs", import.meta.url).href}?${Math.random()}`));
  forgetPlans();
  forgetPacks();
  objects.set(GATEWAY.object_key.manifest_object, parcelManifest());
  objects.set(placesKey(DONG), placesPack([PNU, OTHER]));
  objects.set(
    ENERGY.manifestObject,
    JSON.stringify({
      schema_version: 2,
      unit: ENERGY.unit,
      base_generation: 1,
      pnu_prefix_length: 5,
      patches: [],
      section_packs: {
        schema_version: packPolicy.manifest_section_packs_schema_version,
        format_version: packPolicy.format_version,
        unit_prefix_length: packPolicy.unit_prefix_length,
        document_schema_version: [...(subjectOfLane(ENERGY.name)?.strings ?? ["synthetic.v1"])][0],
        sections: [{ name: "documents", generation: 1, patch_floor: 0 }],
        patches: [],
      },
    }),
  );
  objects.set(
    packKey({ name: "documents", generation: 1 }, null, DONG, ENERGY.packRoot),
    writePack([PNU, OTHER].map((pnu) => ({ key: keyOf(pnu), pages: [JSON.stringify({ of: pnu })] })), { lane: ENERGY.unit, unit: DONG }),
  );
  say({});
});

afterEach(() => {
  vi.unstubAllGlobals();
});

it("answers a document, an absence, a preflight and a HEAD as the Worker does, header for header", async () => {
  const cors = { "accept-encoding": "gzip", origin: ORIGIN };
  const asks: [string, string?, Record<string, string>?][] = [
    [`${ENERGY.prefix}${PNU}`],
    [`${ENERGY.prefix}${PNU}`, "GET", cors],
    [`${ENERGY.prefix}${OTHER}`, "HEAD"],
    [`${ENERGY.prefix}${PNU}`, "OPTIONS", { ...cors, "access-control-request-method": "GET" }],
    [`${ENERGY.prefix}${PNU}`, "GET", { origin: "https://another.invalid" }],
    [`${ENERGY.prefix}${PNU}`, "POST"],
    [`${ENERGY.prefix}${PNU}?schema=9`],
    [`${ENERGY.prefix}${UNKNOWN}/99`],
    [`${ENERGY.prefix}1`],
    [connectionContract.serving_edition.request_path],
    [PARCEL.capabilities],
  ];
  const kept = caches;
  for (const [path, method, headers] of asks) {
    const answered = await function_(path, method, headers);
    vi.stubGlobal("caches", { default: colo() });
    expect(answered, `${method ?? "GET"} ${path}`).toEqual(await worker(path, method, headers));
    vi.stubGlobal("caches", kept);
  }
  const { headers, body } = await function_(`${ENERGY.prefix}${PNU}`);
  expect(JSON.parse(gunzipSync(body).toString())).toEqual({ of: PNU });
  expect(await function_(`${ENERGY.prefix}${PNU}`, "GET", { "if-none-match": headers.etag ?? "", "accept-encoding": "br,gzip" })).toMatchObject({
    status: 304,
    body: Buffer.alloc(0),
  });
});

it("opens a document for a client that does not read gzip, under a weak tag", async () => {
  const { headers } = await function_(`${ENERGY.prefix}${PNU}`);
  for (const said of [{}, { "accept-encoding": "identity" }] as Record<string, string>[]) {
    const plain = await function_(`${ENERGY.prefix}${PNU}`, "GET", said);
    expect(JSON.parse(plain.body.toString())).toEqual({ of: PNU });
    expect(plain.headers["content-encoding"]).toBeUndefined();
    expect(plain.headers.etag).toBe(`W/${headers.etag}`);
    expect((await function_(`${ENERGY.prefix}${PNU}`, "HEAD", said)).body).toHaveLength(0);
  }
});

it("answers nothing without the closed file, and not what the file closes", async () => {
  say({ revision: 1, documents: { [ENERGY.name]: [placeOf(PNU)] } });
  expect([(await function_(`${ENERGY.prefix}${PNU}`)).status, (await function_(`${ENERGY.prefix}${OTHER}`)).status]).toEqual([403, 200]);
  for (const missing of [() => objects.delete(closedPolicy.object_key), () => down.add(closedPolicy.object_key)]) {
    ({ handler } = await import(`${new URL("../dist/index.mjs", import.meta.url).href}?${Math.random()}`));
    missing();
    const shut = await function_(`${ENERGY.prefix}${OTHER}`);
    expect([shut.status, shut.headers["cache-control"]]).toEqual([503, "no-store"]);
  }
});

it("reads the work store alone, signed with the role's key, and asks for a list once in its hold", async () => {
  await function_(`${ENERGY.prefix}${PNU}`);
  const first = signed.length;
  await function_(`${ENERGY.prefix}${PNU}`);
  expect(signed.length).toBe(first);
  const day = new Date().toISOString().slice(0, 10).replaceAll("-", "");
  expect([...new Set(signed)]).toEqual([`synthetic-work.s3.ap-northeast-2.amazonaws.com synthetic/${day}/ap-northeast-2/s3/aws4_request`]);
});

it("answers the paths of the three doors, each by its own lane, and no other", async () => {
  const [building, unitPrice] = [connectionContract.building_by_pnu_gateway, connectionContract.by_pnu_lanes["unit-price"]];
  for (const [path, unit] of [
    [PARCEL.capabilities, "parcel-by-pnu"],
    [ENERGY.capabilities, "parcel-energy-by-pnu"],
    [building.request_path.capabilities, "building-by-pnu"],
    [unitPrice.request_path.capabilities, "unit-price-by-pnu"],
  ]) {
    const { status, body } = await function_(path ?? "");
    expect([status, JSON.parse(body.toString()).unit]).toEqual([200, unit]);
  }
  for (const path of ["/", "/media/display/sha256/0.jpg", "/v1/tiles/manifest.json", "//v1/parcels/by-pnu/1"]) {
    expect((await function_(path)).status, path).toBe(404);
  }
  expect(signed).toEqual([]);
});

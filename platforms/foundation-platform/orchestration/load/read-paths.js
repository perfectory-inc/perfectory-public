// The read paths' load test (root ADR-0649), one k6 script for every scenario of
// config/load-test.contract.json. Everything it asks and every number it holds comes from the contracts:
// the scenario's executor and shape, the SLO thresholds, the flows, the hosts (r2-connections.contract.json
// and cdn-front-door.contract.json own them). No PNU or tile is written here: setup draws them from what is
// served (the runtime manifest and the parcel tiles).
//
// The check runner (orchestration/dagster/aws/prod_check.py, check load-test) runs it as
//   k6 run -e SCENARIO=<name> -e SUMMARY_PATH=<file> --execution-segment <i/n:(i+1)/n> read-paths.js
// once per instance; k6 divides the scenario's rates and VUs among the segments. handleSummary writes the
// metrics, their thresholds and whether the SLO held to SUMMARY_PATH, which the runner prints as JSON lines.
import exec from "k6/execution";
import http from "k6/http";
import { Counter, Rate, Trend } from "k6/metrics";
import { group, sleep } from "k6";

const load = JSON.parse(open("../../config/load-test.contract.json"));
const connections = JSON.parse(open("../../config/r2-connections.contract.json"));
const doors = JSON.parse(open("../../config/cdn-front-door.contract.json"));
const platform = JSON.parse(open("../../config/aws-platform.contract.json"));

const SCENARIO = __ENV.SCENARIO;
const scenario = load.scenarios[SCENARIO];
if (scenario === undefined) throw new Error("SCENARIO is not one of the contract's scenarios");
const flow = load.flows[scenario.flow];

const tilesHost = connections.vector_tile_gateway.public_hostname;
const parcelGateway = connections.parcel_by_pnu_gateway;
const buildingGateway = connections.building_by_pnu_gateway;
const pageHost = doors.doors[load.tile_manifest.door].public_hostname;

// Each Worker's load-test token (aws-platform checks.load.load_tokens, W139b), which the runner read and put in the
// environment: sent on that Worker's hosts so it does not count the run as visitors. The header and the hosts come
// from r2-connections.contract.json (visitor_rate_limit, each gateway's public hostname and its front door's origin).
const tokens = JSON.parse(__ENV.LOAD_TOKENS || "{}");
const tokenByHost = {};
for (const gateway of Object.keys(tokens)) {
  const block = gateway.split(".").reduce((at, key) => at[key], connections);
  const door = Object.values(doors.doors).find((entry) => entry.gateway === gateway);
  for (const host of [block.public_hostname].concat(door ? [door.origin_hostname] : [])) tokenByHost[host] = tokens[gateway];
}

function hostOf(url) {
  return url.split("/")[2];
}

// A lane's path, as the gateway derives it: its kind before the last by-pnu segment (lane.ts withKind).
function lanePrefix(lane) {
  const entry = connections.by_pnu_lanes[lane];
  if (entry === undefined || entry.host !== "parcel_by_pnu_gateway") throw new Error("not a parcel lane: " + lane);
  const parts = parcelGateway.request_path.prefix.split("/");
  parts.splice(parts.lastIndexOf("by-pnu"), 0, entry.kind);
  return parts.join("/");
}

const panelPaths = [parcelGateway.request_path.prefix].concat((flow.parcel_lanes || []).map(lanePrefix));

if (scenario.flow === "journey") {
  const side = 2 * flow.viewport_radius + 1;
  const viewport = side ** 2;
  const explore = flow.explore;
  const tiles = viewport + side + viewport + flow.zoom_out_levels * viewport + explore.zoom_out * viewport + explore.pan * side + explore.zoom_in * viewport;
  const most = flow.units.length * tiles + panelPaths.length + (flow.building ? 1 : 0) + 1;
  if (most > flow.max_requests_per_iteration) throw new Error("the journey could ask " + most + " requests, over its bound");
}
if (scenario.flow === "shadow") {
  const most = 1 + 4 * flow.pnus_per_tile;
  if (most > flow.max_requests_per_iteration) throw new Error("the shadow look could ask " + most + " requests, over its bound");
}
if (scenario.flow === "spread") {
  const most = 1 + flow.pnus_per_tile * (1 + flow.spread_lanes.length);
  if (most > flow.max_requests_per_iteration) throw new Error("the spread look could ask " + most + " requests, over its bound");
}
if (scenario.flow === "cold") {
  const most = 1 + flow.pnus_per_tile + 2 * flow.cache_pair.repeats * (2 * flow.cache_pair.viewport_radius + 1) ** 2;
  if (most > flow.max_requests_per_iteration) throw new Error("the cold look could ask " + most + " requests, over its bound");
}

const edge = new Counter("edge_answers");
// Where an answer's time went, from the front door's Server-Timing (CloudFront: cdn-upstream-fbl is its wait for the
// origin's first byte on a miss, cdn-downstream-fbl its first byte to us; Cloudflare's cfEdge is its edge's time for the
// request and cfWorker the Worker's) and the whole answer by the front door's cache verdict, so a miss's cost is its own
// number. edge_worker_ms is Cloudflare's whole time, cfEdge plus cfWorker: a Worker run where the visitor entered (the
// tile Worker) reports its time as cfWorker apart from cfEdge (2026-12-12: cfEdge 3 ms, cfWorker 588 ms on a cold tile),
// while a placed Worker (the by-PNU Workers, remote-NRT) sends no cfWorker and its run is inside cfEdge (W139c). Reading
// cfEdge alone showed the tile Worker at 4 ms and put its time in the front door's segment.
const latency = new Trend("edge_latency_ms", true);
const timings = {
  "cdn-upstream-fbl": new Trend("edge_upstream_fbl_ms", true),
  "cdn-downstream-fbl": new Trend("edge_downstream_fbl_ms", true),
};
const cloudflareParts = ["cfEdge", "cfWorker"];
const cloudflareTime = new Trend("edge_worker_ms", true);

// The owner's table (contract report.steps_reason): a flow's steps are k6 groups; every sample carries the stage it fell
// in, and each look notes how many VUs were busy and that it started.
const stepOk = new Rate("step_ok");
const vusActive = new Trend("vus_active");
const looksStarted = new Counter("looks_started");

// A k6 duration ("1m", "15s", "1m30s", "500ms") in seconds.
function seconds(text) {
  const units = { ms: 0.001, s: 1, m: 60, h: 3600 };
  let total = 0;
  for (const [, value, unit] of String(text).matchAll(/(\d+(?:\.\d+)?)(ms|s|m|h)/g)) total += Number(value) * units[unit];
  return total;
}

// Where each stage ends, in seconds from the scenario's start: one stage for a scenario of one rate.
const stageEnds = [];
for (const stage of scenario.stages || [{ duration: scenario.duration }]) stageEnds.push((stageEnds[stageEnds.length - 1] || 0) + seconds(stage.duration));

function stageNow() {
  const elapsed = (Date.now() - exec.scenario.startTime) / 1000;
  const at = stageEnds.findIndex((end) => elapsed < end);
  return String(at < 0 ? stageEnds.length - 1 : at);
}

// The SLO and the abort, from the contract alone.
const thresholds = {
  http_req_failed: [{ threshold: "rate<" + load.slo.abort_error_rate, abortOnFail: true, delayAbortEval: load.slo.abort_after }],
};
for (const [kind, slo] of Object.entries(load.slo.kinds)) {
  thresholds["http_req_duration{kind:" + kind + "}"] = ["p(95)<" + slo.p95_ms, "p(99)<" + slo.p99_ms];
  thresholds["http_req_failed{kind:" + kind + "}"] = ["rate<" + load.slo.error_rate];
}
// Report-only sub-metrics: k6 sums a tag only for a sub-metric a threshold declares.
const kinds = Object.keys(load.slo.kinds).concat(["sample"]);
const report = (tags) => { thresholds["edge_answers{" + tags + "}"] = ["count>=0"]; };
for (const kind of kinds) {
  for (const cache of load.report.caches) report("kind:" + kind + ",cache:" + cache);
  for (const cache of load.report.cf_caches) report("kind:" + kind + ",cf_cache:" + cache);
  for (const status of load.report.statuses) report("kind:" + kind + ",status:" + status);
}
for (const kind of kinds) {
  for (const cache of load.report.trend_caches) thresholds["edge_latency_ms{kind:" + kind + ",cache:" + cache + "}"] = ["max>=0"];
  for (const name of ["edge_upstream_fbl_ms", "edge_downstream_fbl_ms", "edge_worker_ms"]) thresholds[name + "{kind:" + kind + "}"] = ["max>=0"];
}
for (const [stage] of stageEnds.entries()) {
  for (const name of Object.values(flow.steps)) {
    thresholds["group_duration{group:::" + name + ",stage:" + stage + "}"] = ["max>=0"];
    thresholds["step_ok{step:" + name + ",stage:" + stage + "}"] = ["rate>=0"];
  }
  thresholds["vus_active{stage:" + stage + "}"] = ["max>=0"];
  thresholds["looks_started{stage:" + stage + "}"] = ["count>=0"];
}
for (const colo of load.report.colos) report("colo:" + colo);
for (const pop of load.report.pops) report("pop:" + pop);

const shape = Object.assign({}, scenario, { exec: scenario.flow });
for (const own of ["instances", "flow", "budget_requests"]) delete shape[own];

export const options = {
  scenarios: { [SCENARIO]: shape },
  thresholds,
  setupTimeout: "5m",
  summaryTrendStats: ["avg", "min", "med", "p(90)", "p(95)", "p(99)", "max"],
  userAgent: "perfectory-load-test/" + load.schema_version,
  discardResponseBodies: true,
};

// This instance's share of the scenario's budget, in looks of the flow's mean size: past it the instance stops itself.
const instances = Number(__ENV.INSTANCES || scenario.instances);
const setupMost = load.sampling.max_probes + 1;
const iterationCeiling = Math.floor((scenario.budget_requests / instances - setupMost) / flow.mean_requests_per_iteration);

function guardBudget() {
  if (exec.instance.iterationsCompleted >= iterationCeiling) exec.test.abort("budget_requests reached");
}

function listed(value, list) {
  return list.indexOf(value) >= 0 ? value : "other";
}

function count(response, kind) {
  const xcache = response.headers["X-Cache"];
  const cfCache = response.headers["Cf-Cache-Status"];
  const ray = response.headers["Cf-Ray"];
  const pop = response.headers["X-Amz-Cf-Pop"];
  const cache = xcache ? listed(xcache.split(" ")[0].toLowerCase(), load.report.caches) : "none";
  latency.add(response.timings.duration, { kind, cache });
  let cloudflare = null;
  for (const part of (response.headers["Server-Timing"] || "").split(",")) {
    const [name, ...fields] = part.trim().split(";");
    const dur = fields.find((field) => field.startsWith("dur="));
    if (!dur) continue;
    if (cloudflareParts.indexOf(name) >= 0) cloudflare = (cloudflare || 0) + Number(dur.slice(4));
    else if (timings[name]) timings[name].add(Number(dur.slice(4)), { kind });
  }
  // A copy the front door holds replays the Server-Timing of the miss that stored it: only a miss's is this answer's.
  if (cloudflare !== null && cache === "miss") cloudflareTime.add(cloudflare, { kind });
  edge.add(1, {
    kind,
    cache,
    cf_cache: cfCache ? listed(cfCache.toLowerCase(), load.report.cf_caches) : "none",
    colo: ray ? listed(ray.split("-").pop(), load.report.colos) : "none",
    pop: pop ? listed(pop.slice(0, 3), load.report.pops) : "none",
    status: listed(String(response.status), load.report.statuses),
  });
}

function params(kind, binary, url) {
  const expected = kind === "sample" ? [200, 204] : load.slo.kinds[kind].expected_statuses;
  const headers = { "Accept-Encoding": "br, gzip", Accept: kind === "page" ? "text/html" : "*/*" };
  const token = tokenByHost[hostOf(url)];
  if (token) headers[connections.visitor_rate_limit.load_token_header] = token;
  return {
    tags: { kind, name: kind },
    headers,
    responseType: binary ? "binary" : "none",
    responseCallback: http.expectedStatuses(...expected),
  };
}

function batch(requests) {
  const responses = http.batch(requests.map((r) => ["GET", r.url, null, params(r.kind, r.binary, r.url)]));
  responses.forEach((response, at) => count(response, requests[at].kind));
  return responses;
}

function expected(kind, response) {
  return (kind === "sample" ? [200, 204] : load.slo.kinds[kind].expected_statuses).indexOf(response.status) >= 0;
}

// One step of a look: its requests together, as one group, and whether every answer was an expected one.
function step(name, requests) {
  return steps(name, [requests])[0];
}

// A step of several moves (a zoom-out of four zooms): each move's requests together, one move after another, the whole
// one group.
function steps(name, moves) {
  const answers = [];
  group(name, () => {
    for (const requests of moves) answers.push(batch(requests));
  });
  stepOk.add(answers.every((responses, move) => responses.every((response, at) => expected(moves[move][at].kind, response))), { step: name });
  return answers;
}

// A look's start: the stage it is in tags every sample after it, with how busy the VUs are.
function begin() {
  guardBudget();
  exec.vu.metrics.tags.stage = stageNow();
  vusActive.add(exec.instance.vusActive);
  looksStarted.add(1);
}

function tileOf(lon, lat, z) {
  const n = 2 ** z;
  const rad = (lat * Math.PI) / 180;
  return {
    x: Math.floor(((lon + 180) / 360) * n),
    y: Math.floor(((1 - Math.log(Math.tan(rad) + 1 / Math.cos(rad)) / Math.PI) / 2) * n),
  };
}

function between(low, high) {
  return low + Math.random() * (high - low);
}

function pick(list) {
  return list[Math.floor(Math.random() * list.length)];
}

// The 19-digit PNUs a decoded parcel tile carries (its pnu property values), without decoding the MVT.
function pnusOf(body) {
  if (!body) return [];
  const bytes = new Uint8Array(body);
  const found = [];
  let run = 0;
  for (let at = 0; at <= bytes.length; at++) {
    const digit = at < bytes.length && bytes[at] >= 48 && bytes[at] <= 57;
    if (digit) {
      run++;
      continue;
    }
    if (run === 19) {
      let pnu = "";
      for (let i = at - 19; i < at; i++) pnu += String.fromCharCode(bytes[i]);
      found.push(pnu);
    }
    run = 0;
  }
  return found;
}

export function setup() {
  const manifest = http.get("https://" + pageHost + load.tile_manifest.path, {
    tags: { kind: "sample", name: "manifest" },
    responseType: "text",
    headers: { Accept: "application/json" },
  });
  if (manifest.status !== 200) throw new Error("the runtime manifest answered " + manifest.status);
  const relay = "https://" + pageHost + load.tile_manifest.relay_prefix;
  const units = {};
  for (const [name, unit] of Object.entries(manifest.json().publication_units)) {
    const template = unit.source.tiles_url_template.replace(relay, "https://" + tilesHost);
    if (!template.startsWith("https://" + tilesHost + "/")) throw new Error("unit " + name + " is not on the tile host");
    const layer = Object.values(unit.layers)[0];
    units[name] = { template, min: layer.tile_min_zoom, max: layer.tile_max_zoom };
  }
  const seedUnit = units[load.sampling.seed_unit];
  if (seedUnit === undefined) throw new Error("the manifest has no " + load.sampling.seed_unit);
  const [west, south, east, north] = flow.bbox || load.sampling.bbox;
  const z = load.sampling.seed_zoom;
  const seeds = [];
  for (let probes = 0; probes < load.sampling.max_probes && seeds.length < load.sampling.seeds; probes += load.sampling.probe_batch) {
    const tiles = [];
    for (let i = 0; i < load.sampling.probe_batch; i++) tiles.push(tileOf(between(west, east), between(south, north), z));
    const responses = batch(tiles.map((t) => ({ url: tileUrl(seedUnit, z, t.x, t.y), kind: "sample" })));
    responses.forEach((response, at) => {
      if (response.status === 200) seeds.push(tiles[at]);
    });
  }
  if (seeds.length < load.sampling.min_seeds) throw new Error("only " + seeds.length + " seed tiles have parcels");
  return { units, seeds };
}

function tileUrl(unit, z, x, y) {
  return unit.template.replace("{z}", z).replace("{x}", x).replace("{y}", y);
}

// The tiles of a block of the map: every unit whose layer has this zoom, centre tile first.
function viewport(data, z, cells, binaryCentre) {
  const requests = [];
  for (const name of flow.units) {
    const unit = data.units[name];
    if (unit === undefined || z < unit.min || z > unit.max) continue;
    cells.forEach((cell, at) =>
      requests.push({
        url: tileUrl(unit, z, cell.x, cell.y),
        kind: "tile",
        binary: binaryCentre && at === 0 && name === load.sampling.seed_unit,
      }),
    );
  }
  return requests;
}

function around(cx, cy, radius) {
  const cells = [{ x: cx, y: cy }];
  for (let dx = -radius; dx <= radius; dx++) {
    for (let dy = -radius; dy <= radius; dy++) if (dx || dy) cells.push({ x: cx + dx, y: cy + dy });
  }
  return cells;
}

function think() {
  sleep(between(flow.think_seconds[0], flow.think_seconds[1]));
}

export function journey(data) {
  begin();
  const names = flow.steps;
  const radius = flow.viewport_radius;
  const seed = pick(data.seeds);
  let z = flow.start_zoom;
  let cx = seed.x;
  const cy = seed.y;
  step(names.open, viewport(data, z, around(cx, cy, radius), false));
  think();
  // A pan: the block moves one tile and one new column comes in.
  const dx = Math.random() < 0.5 ? -1 : 1;
  cx += dx;
  const column = [];
  for (let dy = -radius; dy <= radius; dy++) column.push({ x: cx + dx * radius, y: cy + dy });
  step(names.pan, viewport(data, z, column, false));
  think();
  // A zoom in around one of the four children of the centre.
  z += 1;
  const zx = 2 * cx + (Math.random() < 0.5 ? 0 : 1);
  const zy = 2 * cy + (Math.random() < 0.5 ? 0 : 1);
  const tiles = step(names.zoom, viewport(data, z, around(zx, zy, radius), true));
  const centre = tiles.find((response) => response.request && response.body);
  const pnus = pnusOf(centre ? centre.body : null);
  think();
  if (pnus.length === 0) return;
  const pnu = pick(pnus);
  const panels = panelPaths.map((prefix) => ({ url: "https://" + parcelGateway.public_hostname + prefix + pnu, kind: "panel" }));
  if (flow.building) {
    const query = buildingGateway.request_path.accepted_queries[0];
    panels.push({ url: "https://" + buildingGateway.public_hostname + buildingGateway.request_path.prefix + pnu + (query ? "?" + query : ""), kind: "panel" });
  }
  step(names.click, panels);
  think();
  step(names.page, [{ url: "https://" + pageHost + flow.page_path.replace("{pnu}", pnu), kind: "page" }]);
  if (Math.random() < flow.mix.explore_share) explore(data, seed);
}

// The mix's exploration (flows.journey.mix): from start_zoom over the seed, four zoom-outs, then a free exploration.
function explore(data, seed) {
  const radius = flow.viewport_radius;
  const top = flow.start_zoom;
  const parent = (z) => ({ x: seed.x >> (load.sampling.seed_zoom - z), y: seed.y >> (load.sampling.seed_zoom - z) });
  think();
  const outs = [];
  for (let level = 1; level <= flow.zoom_out_levels; level++) {
    const at = parent(top - level);
    outs.push(viewport(data, top - level, around(at.x, at.y, radius), false));
  }
  steps(flow.steps.zoom_out, outs);
  think();
  const moves = [];
  let z = top;
  for (let i = 0; i < flow.explore.zoom_out; i++) {
    z -= 1;
    const at = parent(z);
    moves.push(viewport(data, z, around(at.x, at.y, radius), false));
  }
  let { x, y } = parent(z);
  for (let i = 0; i < flow.explore.pan; i++) {
    const dx = Math.random() < 0.5 ? -1 : 1;
    x += dx;
    const column = [];
    for (let dy = -radius; dy <= radius; dy++) column.push({ x: x + dx * radius, y: y + dy });
    moves.push(viewport(data, z, column, false));
  }
  for (let i = 0; i < flow.explore.zoom_in; i++) {
    z += 1;
    x = 2 * x + (Math.random() < 0.5 ? 0 : 1);
    y = 2 * y + (Math.random() < 0.5 ? 0 : 1);
    moves.push(viewport(data, z, around(x, y, radius), false));
  }
  steps(flow.steps.explore, moves);
}

export function cold(data) {
  begin();
  const seed = pick(data.seeds);
  const scale = 2 ** (flow.zoom - load.sampling.seed_zoom);
  const jitter = () => Math.floor(between(-flow.jitter_tiles, flow.jitter_tiles + scale));
  const x = seed.x * scale + jitter();
  const y = seed.y * scale + jitter();
  const [tile] = step(flow.steps.tile, [{ url: tileUrl(data.units[load.sampling.seed_unit], flow.zoom, x, y), kind: "tile", binary: true }]);
  const pnus = pnusOf(tile.body);
  const chosen = [];
  for (let i = 0; i < flow.pnus_per_tile && pnus.length > 0; i++) chosen.push(pnus.splice(Math.floor(Math.random() * pnus.length), 1)[0]);
  if (chosen.length > 0) {
    step(flow.steps.click, chosen.map((pnu) => ({ url: "https://" + parcelGateway.public_hostname + parcelGateway.request_path.prefix + pnu, kind: "panel" })));
  }
  if (Math.random() < flow.cache_pair.share) cachePair(data, x, y);
}

// The cache's part (flows.cold.cache_pair): one viewport of parcel tiles asked again and again, then a viewport moved by
// its own width each time; each viewport one group, so the two medians are the seconds with and without the cache.
function cachePair(data, x, y) {
  const pair = flow.cache_pair;
  const unit = data.units[load.sampling.seed_unit];
  const width = 2 * pair.viewport_radius + 1;
  const block = (cx, cy) => around(cx, cy, pair.viewport_radius).map((cell) => ({ url: tileUrl(unit, flow.zoom, cell.x, cell.y), kind: "tile" }));
  for (let i = 0; i < pair.repeats; i++) step(flow.steps.same, block(x, y));
  for (let i = 1; i <= pair.repeats; i++) step(flow.steps.shifted, block(x + i * width, y));
}

// The shadow read store against the packs (root ADR-0651, flows.shadow): the 시도 its lane projects (its environment in
// config/aws-platform.contract.json) and the read path's base address, which the runner checked (prod_check.py).
const shadowLane = flow.shadow_lane;
let shadowSido = null;
let shadowBase = null;
if (shadowLane !== undefined) {
  const projecting = Object.values(platform.collect.lanes).find((lane) => lane.environment && lane.environment.LANE === shadowLane && lane.environment.SHADOW_SIDO);
  if (projecting === undefined) throw new Error("no lane projects " + shadowLane + " into the shadow table");
  shadowSido = projecting.environment.SHADOW_SIDO;
  shadowBase = __ENV.SHADOW_URL;
  if (!shadowBase) throw new Error("a shadow scenario needs SHADOW_URL");
  for (const path of ["r2", "dynamodb"]) {
    for (const read of ["cold", "warm"]) thresholds["shadow_ms{path:" + path + ",read:" + read + "}"] = ["max>=0"];
  }
  for (const read of ["cold", "warm"]) {
    for (const outcome of ["equal", "unequal", "skipped"]) thresholds["shadow_compared{read:" + read + ",outcome:" + outcome + "}"] = ["count>=0"];
  }
}
const shadowMs = new Trend("shadow_ms", true);
const shadowCompared = new Counter("shadow_compared");

// Whether two answers are the same: the same status, and for a document the same bytes (k6 decodes the gzip of each).
function sameAnswer(packs, shadow) {
  if (shadow.headers["X-Shadow-Skip"]) return "skipped";
  if (packs.status !== shadow.status) return "unequal";
  if (packs.status !== 200) return "equal";
  const a = new Uint8Array(packs.body);
  const b = new Uint8Array(shadow.body);
  if (a.length !== b.length) return "unequal";
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return "unequal";
  return "equal";
}

export function shadow(data) {
  begin();
  const seed = pick(data.seeds);
  const scale = 2 ** (flow.zoom - load.sampling.seed_zoom);
  const jitter = () => Math.floor(between(-flow.jitter_tiles, flow.jitter_tiles + scale));
  const [tile] = step(flow.steps.tile, [{ url: tileUrl(data.units[load.sampling.seed_unit], flow.zoom, seed.x * scale + jitter(), seed.y * scale + jitter()), kind: "tile", binary: true }]);
  const pnus = pnusOf(tile.body).filter((pnu) => pnu.startsWith(shadowSido));
  const chosen = [];
  for (let i = 0; i < flow.pnus_per_tile && pnus.length > 0; i++) chosen.push(pnus.splice(Math.floor(Math.random() * pnus.length), 1)[0]);
  if (chosen.length === 0) return;
  const path = lanePrefix(shadowLane);
  const requests = [];
  for (const pnu of chosen) {
    requests.push({ url: "https://" + parcelGateway.public_hostname + path + pnu, kind: "panel", binary: true });
    requests.push({ url: shadowBase + path + pnu, kind: "panel", binary: true });
  }
  for (const read of ["cold", "warm"]) {
    const answers = step(flow.steps[read], requests);
    for (let at = 0; at < answers.length; at += 2) {
      shadowMs.add(answers[at].timings.duration, { path: "r2", read });
      shadowMs.add(answers[at + 1].timings.duration, { path: "dynamodb", read });
      shadowCompared.add(1, { read, outcome: sameAnswer(answers[at], answers[at + 1]) });
    }
  }
}

// The packs' cold read on keys over every 시도 and lane (root ADR-0651, flows.spread): one tile of the country's
// sampling, and each chosen PNU read once on the panel path and on every lane of spread_lanes, each answer's own latency
// kept by lane (spread_ms).
const spreadPaths = flow.spread_lanes === undefined ? [] : [["panel", parcelGateway.request_path.prefix]].concat(flow.spread_lanes.map((lane) => [lane, lanePrefix(lane)]));
for (const [lane] of spreadPaths) thresholds["spread_ms{lane:" + lane + "}"] = ["max>=0"];
const spreadMs = new Trend("spread_ms", true);

export function spread(data) {
  begin();
  const seed = pick(data.seeds);
  const scale = 2 ** (flow.zoom - load.sampling.seed_zoom);
  const jitter = () => Math.floor(between(-flow.jitter_tiles, flow.jitter_tiles + scale));
  const [tile] = step(flow.steps.tile, [{ url: tileUrl(data.units[load.sampling.seed_unit], flow.zoom, seed.x * scale + jitter(), seed.y * scale + jitter()), kind: "tile", binary: true }]);
  const pnus = pnusOf(tile.body);
  const chosen = [];
  for (let i = 0; i < flow.pnus_per_tile && pnus.length > 0; i++) chosen.push(pnus.splice(Math.floor(Math.random() * pnus.length), 1)[0]);
  if (chosen.length === 0) return;
  const lanes = [];
  const requests = [];
  for (const pnu of chosen) {
    for (const [lane, path] of spreadPaths) {
      lanes.push(lane);
      requests.push({ url: "https://" + parcelGateway.public_hostname + path + pnu, kind: "panel" });
    }
  }
  const answers = step(flow.steps.first, requests);
  answers.forEach((answer, at) => spreadMs.add(answer.timings.duration, { lane: lanes[at] }));
}

export function handleSummary(data) {
  const metrics = {};
  let held = true;
  for (const [name, metric] of Object.entries(data.metrics)) {
    metrics[name] = { type: metric.type, values: metric.values, thresholds: metric.thresholds };
    if (name.startsWith("http_req_") && metric.thresholds) {
      for (const verdict of Object.values(metric.thresholds)) held = held && verdict.ok;
    }
  }
  const summary = { scenario: SCENARIO, slo_held: held, state: data.state, metrics };
  return { [__ENV.SUMMARY_PATH]: JSON.stringify(summary) };
}

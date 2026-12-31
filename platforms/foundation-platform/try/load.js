// Documents of parcels at one rate, tiles at a rate that goes up step by step: what the tiles do to the documents.
import http from "k6/http";
import { Trend, Counter } from "k6/metrics";

const HOST = __ENV.HOST;
const STEP = 25;
const DOCUMENTS = Number(__ENV.DOCUMENTS || 40);
const TILES = (__ENV.TILES || "0,50,100,200,400,600,800").split(",").map(Number);
const [TOWNS, LANDS] = [200, 2000];
const MAPS = [["map_parcels", 0.6], ["map_zoning", 0.9], ["map_places", 1]];

const documents = {};
const tiles = {};
const failed = {};
for (const rate of TILES) {
  documents[rate] = new Trend(`documents_ms_at_${rate}`);
  tiles[rate] = new Trend(`tiles_ms_at_${rate}`);
  failed[rate] = new Counter(`failed_at_${rate}`);
}

const scenarios = {};
TILES.forEach((rate, at) => {
  const every = { executor: "constant-arrival-rate", timeUnit: "1s", duration: `${STEP}s`, startTime: `${at * (STEP + 5)}s` };
  const step = { env: { STEP_RATE: String(rate) } };
  scenarios[`documents_${rate}`] = { ...every, ...step, rate: DOCUMENTS, preAllocatedVUs: 150, exec: "land" };
  if (rate > 0) scenarios[`tiles_${rate}`] = { ...every, ...step, rate, preAllocatedVUs: 600, exec: "tile" };
});

export const options = { scenarios, discardResponseBodies: true, summaryTrendStats: ["count", "med", "p(95)", "p(99)", "max"] };

export function setup() {
  return http.get(`${HOST}/v1/maps`, { responseType: "text" }).json("maps");
}

const below = (most) => Math.floor(Math.random() * most);

function counted(answer, trend) {
  trend[__ENV.STEP_RATE].add(answer.timings.duration);
  if (answer.status !== 200) failed[__ENV.STEP_RATE].add(1);
}

export function land() {
  const number = `99999${String(below(TOWNS)).padStart(5, "0")}1${String(1 + below(LANDS)).padStart(4, "0")}0000`;
  counted(http.get(`${HOST}/v1/parcels/${number}`, { tags: { name: "document" } }), documents);
}

export function tile(maps) {
  const drawn = Math.random();
  const [map] = MAPS.find(([, upTo]) => drawn < upTo);
  const zoom = 14 + below(3);
  const wide = 2 ** (zoom - 10);
  const path = maps[map].tiles
    .replace("{z}", zoom)
    .replace("{x}", 870 * wide + below(8 * wide))
    .replace("{y}", 396 * wide + below(wide));
  counted(http.get(`${HOST}${path}`, { tags: { name: "tile" } }), tiles);
}

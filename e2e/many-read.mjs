import { readdirSync, readFileSync } from "node:fs";
const dir = process.argv[2];
const lines = (f) => readFileSync(`${dir}/${f}`, "utf8").trim().split("\n");
function profile(run, t0, phases, secs) {
  let got; try { got = JSON.parse(readFileSync(`${dir}/${run}.cpu.json`, "utf8")); } catch (e) { return console.log("no profile", String(e)); }
  const { from, profile: p } = got; const node = new Map(p.nodes.map((n) => [n.id, n])); const parent = new Map();
  for (const n of p.nodes) for (const c of n.children ?? []) parent.set(c, n.id);
  const label = ({ callFrame: f }) => `${f.functionName || "?"} ${f.url.split("/").slice(-2).join("/").slice(-46)}:${f.lineNumber}:${f.columnNumber}`;
  let t = from; const samples = p.samples.map((id, i) => [id, (t += p.timeDeltas[i] / 1000)]);
  const tell = (name, set) => {
    const self = new Map(), all = new Map(); let busy = 0;
    for (const [id] of set) {
      const own = node.get(id); if (own.callFrame.functionName === "(idle)") continue; busy++;
      self.set(label(own), (self.get(label(own)) ?? 0) + 1);
      const seen = new Set(); for (let x = id; x !== undefined; x = parent.get(x)) seen.add(label(node.get(x)));
      for (const l of seen) all.set(l, (all.get(l) ?? 0) + 1);
    }
    console.log(`-- ${run} ${name}: ${set.length} samples, ${busy} busy`);
    const top = (m, n) => [...m].sort((x, y) => y[1] - x[1]).slice(0, n).map(([l, c]) => `   ${(100 * c / busy).toFixed(1).padStart(5)}% ${l}`).join("\n");
    console.log("  self\n" + top(self, 18)); console.log("  with what it calls\n" + top(all, 45));
  };
  for (const [name, a, b] of phases.filter(([n]) => ["open 300", "open 500", "500 idle", "back"].includes(n))) tell(name, samples.filter(([, at]) => at >= t0 + a * 1000 && at < t0 + b * 1000));
  const held = secs.filter((s) => s.at > t0 && s.loop >= 300);
  tell("seconds the loop was held 300 ms", samples.filter(([, at]) => held.some((s) => at > s.at - 1000 && at <= s.at)));
}
for (const run of ["main", "apart"]) {
console.log("=====", run);
const w = lines(`${run}.log`).map((l) => JSON.parse(l.slice(2)));
const gcs = w.filter((x) => x.gc !== undefined);
const secs = w.filter((x) => x.loop !== undefined);
const KIND = { 1: "scavenge", 4: "major", 8: "incremental", 16: "weak", 2: "minor-ms" };
const [head, ...rows] = lines(`${run}.csv`).map((l) => l.split(","));
const col = Object.fromEntries(head.map((n, i) => [n, i]));
const at = (r) => { const t = Number(r[col.timestamp]); return t < 1e11 ? t * 1000 : t; };
const reads = rows.filter((r) => r[0] === "http_req_duration" && /gongzzang_talk/.test(r.join(","))).map((r) => ({ end: at(r), ms: Number(r[col.metric_value]), name: r[col.name] }));
const q = (a, p) => { const s = [...a].sort((x, y) => x - y); return s.length ? Math.round(s[Math.ceil(p * s.length) - 1]) : null; };
const t0 = Math.min(...rows.filter((r) => r[0] === "vus_active").map(at));
console.log("start", new Date(t0).toISOString(), "reads", reads.length, "csv time sample", rows[0][col.timestamp]);
const phases = [["open 300", 0, 60], ["300 idle", 60, 90], ["open 500", 90, 150], ["500 idle", 150, 210], ["back", 210, 240], ["after", 240, 300], ["minute after", 210, 270]];
const delta = (list, k) => (list.length ? (list.at(-1)[k] ?? 0) - (list[0][k] ?? 0) : 0);
for (const [name, a, b] of phases) {
  const inside = (t) => t >= t0 + a * 1000 && t < t0 + b * 1000;
  const r = reads.filter((x) => inside(x.end)), g = gcs.filter((x) => inside(x.at)), s = secs.filter((x) => inside(x.at));
  const by = {}; for (const x of g) { const k = KIND[x.gc] ?? x.gc; by[k] ??= [0, 0, 0]; by[k][0]++; by[k][1] += x.ms; by[k][2] = Math.max(by[k][2], x.ms); }
  console.log(name.padEnd(13), `reads ${r.length} mid ${q(r.map((x) => x.ms), .5)} p95 ${q(r.map((x) => x.ms), .95)} max ${q(r.map((x) => x.ms), 1)}`,
    `| loop p95 ${q(s.map((x) => x.loop), .95)} max ${q(s.map((x) => x.loop), 1)} | cpu ${Math.round(delta(s, "usage_usec") / 1e4 / (b - a) / .25)}% throttled ${Math.round(delta(s, "throttled_usec") / 1e4 / (b - a))}% of time`,
    `| rss ${q(s.map((x) => x.rss / 1024), .5)} heap ${q(s.map((x) => x.heapUsed / 1024), .5)} ext ${q(s.map((x) => x.external / 1024), .5)} ab ${q(s.map((x) => x.arrayBuffers / 1024), .5)} limit ${s[0]?.limit} sockets ${q(s.map((x) => x.sockets), .5)}`,
    "| gc", Object.entries(by).map(([k, v]) => `${k} ${v[0]}x ${Math.round(v[1])}ms max ${Math.round(v[2])}`).join(", "));
}
// Of the reads slower than 300 ms, and of the others: how many had this under them.
const under = (x, list, long) => list.some((g) => g.ms >= long && g.at < x.end && g.at + g.ms > x.end - x.ms);
const loops = (x, long) => secs.some((s) => s.loop >= long && s.at - 1000 < x.end && s.at > x.end - x.ms);
for (const [name, set] of [["slow", reads.filter((x) => x.ms > 300)], ["others", reads.filter((x) => x.ms <= 300)]])
  console.log(name, set.length, "major gc >=50ms:", set.filter((x) => under(x, gcs.filter((g) => g.gc !== 1), 50)).length, "scavenge >=50ms:", set.filter((x) => under(x, gcs.filter((g) => g.gc === 1), 50)).length, "loop held >=100ms:", set.filter((x) => loops(x, 100)).length, ">=300ms:", set.filter((x) => loops(x, 300)).length);
console.log("longest gc", [...gcs].sort((a, b) => b.ms - a.ms).slice(0, 12).map((g) => `${Math.round((g.at - t0) / 1000)}s ${KIND[g.gc] ?? g.gc} ${Math.round(g.ms)}ms`).join("; "));
console.log("slowest reads", [...reads].sort((a, b) => b.ms - a.ms).slice(0, 15).map((r) => `${Math.round((r.end - t0) / 1000)}s ${Math.round(r.ms)}ms`).join("; "));
console.log("worst seconds", [...secs].filter((s) => s.at > t0).sort((a, b) => b.loop - a.loop).slice(0, 15).map((s) => `${Math.round((s.at - t0) / 1000)}s ${s.loop}ms`).join("; "));
const s = JSON.parse(readFileSync(`${dir}/${run}.json`, "utf8")).metrics;
for (const n of ["back_ms", "read_again", "stream_cut", "stream_refused", "caught_up_ms"]) console.log(n, JSON.stringify(s[n]?.values));

profile(run, t0, phases, secs);
}

console.log("== held");
const held = lines("held.log").map((l) => JSON.parse(l.slice(2)));
for (const x of held.filter((x) => x.snapshot)) console.log(JSON.stringify(x));
function sizes(file) {
  const snap = JSON.parse(readFileSync(file, "utf8"));
  const { node_fields, node_types } = snap.snapshot.meta; const n = node_fields.length;
  const [ty, na, si] = ["type", "name", "self_size"].map((f) => node_fields.indexOf(f));
  const out = new Map();
  for (let i = 0; i < snap.nodes.length; i += n) {
    const type = node_types[ty][snap.nodes[i + ty]]; let name = snap.strings[snap.nodes[i + na]];
    if (type === "string" || type === "concatenated string" || type === "sliced string") name = "";
    const key = `${type} ${name.slice(0, 60)}`; const o = out.get(key) ?? [0, 0]; o[0]++; o[1] += snap.nodes[i + si]; out.set(key, o);
  }
  return out;
}
const files = readdirSync(dir).filter((f) => f.endsWith(".heapsnapshot")).sort();
if (files.length >= 2) {
  const [a, b] = [sizes(`${dir}/${files[0]}`), sizes(`${dir}/${files.at(-1)}`)];
  const rows = [...b].map(([k, [c, z]]) => [k, c - (a.get(k)?.[0] ?? 0), z - (a.get(k)?.[1] ?? 0)]);
  console.log("grew KB in all", Math.round(rows.reduce((t, r) => t + r[2], 0) / 1024));
  for (const [k, c, z] of rows.sort((x, y) => y[2] - x[2]).slice(0, 70)) console.log(`${String(Math.round(z / 1024)).padStart(7)} KB ${(c / 500).toFixed(1).padStart(7)} a screen  ${k}`);
}

import { readFileSync } from "node:fs";
const [dir, ...runs] = process.argv.slice(2);
for (const run of runs) {
console.log("=====", run);
const lines = (f) => readFileSync(`${dir}/${f}`, "utf8").trim().split("\n");
const [head, ...rows] = lines(`${run}.csv`).map((l) => l.split(","));
const col = Object.fromEntries(head.map((n, i) => [n, i]));
const at = (r) => { const t = Number(r[col.timestamp]); return t < 1e11 ? t * 1000 : t; };
const value = (r) => Number(r[col.metric_value]);
const q = (a, p) => { const s = [...a].sort((x, y) => x - y); return s.length ? Math.round(s[Math.ceil(p * s.length) - 1]) : null; };
const took = rows.filter((r) => r[0] === "http_req_duration");
const isTyping = (r) => r[col.name] === "typing";
const isSaying = (r) => r[col.name] === "saying";
const reads = took.filter((r) => /gongzzang_talk/.test(r.join(",")) && !isTyping(r) && !isSaying(r));
const words = took.filter(isSaying);
const dropped = rows.filter((r) => r[0] === "typing_dropped");
const says = took.filter(isTyping);
const sizes = lines(`${run}.sizes`).map((l) => l.trim().split(/ +/)).map(([t, name, usage, throttled, anon]) => ({ t: Number(t), name, usage: Number(usage), throttled: Number(throttled), anon: Number(anon) }));
const t0 = Math.min(...rows.filter((r) => r[0] === "vus_active").map(at));
const phases = [["500 quiet", 65, 80], ["200 type", 80, 110], ["300 type", 120, 150], ["500 type", 160, 190], ["after", 190, 200]];
const w5 = (inside) => words.filter((x) => inside(at(x))).map(value);
for (const [name, a, b] of phases) {
  const inside = (t) => t >= t0 + a * 1000 && t < t0 + b * 1000;
  const r = reads.filter((x) => inside(at(x))).map(value), s = says.filter((x) => inside(at(x)));
  const ok = s.filter((x) => x[col.status] === "204");
  const used = [...new Set(sizes.map((x) => x.name))].sort().map((who) => {
    const w = sizes.filter((x) => x.name === who && inside(x.t));
    if (w.length < 2) return `${who} -`;
    const ms = (k) => (w.at(-1)[k] - w[0][k]) / 1000 / ((w.at(-1).t - w[0].t) / 1000);
    return `${who} ${Math.round(ms("usage"))}ms/s (${Math.round(ms("usage") / 2.5)}% of 0.25) held ${Math.round(ms("throttled"))}ms/s mem max ${Math.round(Math.max(...w.map((x) => x.anon)) / 1048576)}MB`;
  });
  console.log(name.padEnd(13), `reads ${r.length} mid ${q(r, .5)} p95 ${q(r, .95)} max ${q(r, 1)} | typing ${s.length} (${Math.round(s.length / (b - a) * 10) / 10}/s) ok ${ok.length} mid ${q(s.map(value), .5)} p95 ${q(s.map(value), .95)} dropped ${dropped.filter((x) => inside(at(x))).length} | words ${w5(inside).length} p95 ${q(w5(inside), .95)} max ${q(w5(inside), 1)} |`, used.join(" | "));
}
const statuses = {};
for (const r of [...reads, ...says, ...words]) { const k = `${isTyping(r) ? "typing" : isSaying(r) ? "words" : "read"} ${r[col.status]}`; statuses[k] = (statuses[k] ?? 0) + 1; }
console.log("answers", JSON.stringify(statuses));
const sum = (metric, until) => rows.filter((r) => r[0] === metric && at(r) < t0 + until * 1000).reduce((n, r) => n + value(r), 0);
console.log("not sent for want of users", sum("dropped_iterations", 1e6));
}

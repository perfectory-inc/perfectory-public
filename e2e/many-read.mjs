import { readFileSync } from "node:fs";
const dir = process.argv[2];
const lines = (f) => readFileSync(`${dir}/${f}`, "utf8").trim().split("\n");
const [head, ...rows] = lines("run.csv").map((l) => l.split(","));
const col = Object.fromEntries(head.map((n, i) => [n, i]));
const at = (r) => { const t = Number(r[col.timestamp]); return t < 1e11 ? t * 1000 : t; };
const value = (r) => Number(r[col.metric_value]);
const q = (a, p) => { const s = [...a].sort((x, y) => x - y); return s.length ? Math.round(s[Math.ceil(p * s.length) - 1]) : null; };
const took = rows.filter((r) => r[0] === "http_req_duration");
const isTyping = (r) => r[col.name] === "typing";
const reads = took.filter((r) => /gongzzang_talk/.test(r.join(",")) && !isTyping(r));
const says = took.filter(isTyping);
const sizes = lines("sizes.txt").map((l) => l.trim().split(/ +/)).map(([t, name, usage, throttled, anon]) => ({ t: Number(t), name, usage: Number(usage), throttled: Number(throttled), anon: Number(anon) }));
const t0 = Math.min(...rows.filter((r) => r[0] === "vus_active").map(at));
const phases = [["500 quiet", 155, 190], ["50 type", 190, 230], ["100 type", 230, 270], ["50 type, cut", 285, 315], ["minute after", 285, 345], ["500 type", 355, 385], ["whole", 0, 390]];
for (const [name, a, b] of phases) {
  const inside = (t) => t >= t0 + a * 1000 && t < t0 + b * 1000;
  const r = reads.filter((x) => inside(at(x))).map(value), s = says.filter((x) => inside(at(x)));
  const ok = s.filter((x) => x[col.status] === "204");
  const used = ["gongzzang-web", "member-api", "db"].map((who) => {
    const w = sizes.filter((x) => x.name === who && inside(x.t));
    if (w.length < 2) return `${who} -`;
    const ms = (k) => (w.at(-1)[k] - w[0][k]) / 1000 / ((w.at(-1).t - w[0].t) / 1000);
    return `${who} ${Math.round(ms("usage"))}ms/s (${Math.round(ms("usage") / 2.5)}% of 0.25) held ${Math.round(ms("throttled"))}ms/s mem max ${Math.round(Math.max(...w.map((x) => x.anon)) / 1048576)}MB`;
  });
  console.log(name.padEnd(13), `reads ${r.length} mid ${q(r, .5)} p95 ${q(r, .95)} max ${q(r, 1)} | typing ${s.length} (${Math.round(s.length / (b - a) * 10) / 10}/s) ok ${ok.length} mid ${q(s.map(value), .5)} p95 ${q(s.map(value), .95)} |`, used.join(" | "));
}
const statuses = {};
for (const r of [...reads, ...says]) { const k = `${isTyping(r) ? "typing" : "read"} ${r[col.status]}`; statuses[k] = (statuses[k] ?? 0) + 1; }
console.log("answers", JSON.stringify(statuses));
const sum = (metric, until) => rows.filter((r) => r[0] === metric && at(r) < t0 + until * 1000).reduce((n, r) => n + value(r), 0);
const loud = sum("typing_loud", 285);
console.log(`told before the cut: ${loud} loud, heard ${sum("typing_heard", 300)}, expected about ${Math.round(loud * 500 / 30)}`);
console.log("dropped", sum("dropped_iterations", 1e6), "back within", q(rows.filter((r) => r[0] === "back_ms").map(value), 1));

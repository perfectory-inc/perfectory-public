import { readFileSync, writeSync } from "node:fs";
import { monitorEventLoopDelay, PerformanceObserver, performance } from "node:perf_hooks";
import v8 from "node:v8";
import { Session } from "node:inspector";
import { writeFileSync } from "node:fs";
import { isMainThread } from "node:worker_threads";
if (isMainThread) {
  const say = (what) => writeSync(1, `W ${JSON.stringify(what)}\n`);
  new PerformanceObserver((list) => {
    for (const { startTime, duration, detail } of list.getEntries())
      say({ gc: detail.kind, at: Math.round(performance.timeOrigin + startTime), ms: Math.round(duration * 10) / 10 });
  }).observe({ entryTypes: ["gc"] });
  const loop = monitorEventLoopDelay({ resolution: 10 });
  loop.enable();
  const cpu = () => {
    try {
      return Object.fromEntries(readFileSync("/sys/fs/cgroup/cpu.stat", "utf8").trim().split("\n").map((l) => l.split(" ")).filter(([k]) => /usage_usec|throttled/.test(k)).map(([k, v]) => [k, Number(v)]));
    } catch { return {}; }
  };
  setInterval(() => {
    const m = process.memoryUsage();
    say({ at: Date.now(), loop: Math.round(loop.max / 1e6), ...cpu(), ...Object.fromEntries(Object.entries(m).map(([k, v]) => [k, Math.round(v / 1024)])), limit: Math.round(v8.getHeapStatistics().heap_size_limit / 1048576), sockets: process.getActiveResourcesInfo().filter((r) => /TCP/.test(r)).length });
    loop.reset();
  }, 1000).unref();
  if (process.env.WATCH_CPU) {
    const session = new Session();
    session.connect();
    session.post("Profiler.enable");
    session.post("Profiler.setSamplingInterval", { interval: 10000 });
    session.post("Profiler.start");
    const from = Date.now();
    process.on("SIGWINCH", () => session.post("Profiler.stop", (_, { profile }) => {
      writeFileSync(`/many/${process.env.WATCH_CPU}.cpu.json`, JSON.stringify({ from, profile }), { mode: 0o644 });
      say({ profiled: process.env.WATCH_CPU });
    }));
  }
  process.on("SIGUSR2", () => {
    v8.setFlagsFromString("--expose-gc");
    const m = () => Object.fromEntries(Object.entries(process.memoryUsage()).map(([k, v]) => [k, Math.round(v / 1024)]));
    const file = `/many/heap-${Date.now()}.heapsnapshot`;
    v8.writeHeapSnapshot(file);
    say({ snapshot: file, after: m(), sockets: process.getActiveResourcesInfo().filter((r) => /TCP/.test(r)).length });
  });
}

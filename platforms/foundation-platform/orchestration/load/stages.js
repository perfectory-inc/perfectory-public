// A scenario's stages as the load scripts tag their samples (config/load-test.contract.json report.steps_reason):
// where each stage ends and which one a moment falls in. Shared by read-paths.js and services.js.
import exec from "k6/execution";

// A k6 duration ("1m", "15s", "1m30s", "500ms") in seconds.
export function seconds(text) {
  const units = { ms: 0.001, s: 1, m: 60, h: 3600 };
  let total = 0;
  for (const [, value, unit] of String(text).matchAll(/(\d+(?:\.\d+)?)(ms|s|m|h)/g)) total += Number(value) * units[unit];
  return total;
}

// Where each stage ends, in seconds from the scenario's start: one stage for a scenario of one rate.
export function stageEnds(scenario) {
  const ends = [];
  for (const stage of scenario.stages || [{ duration: scenario.duration }]) ends.push((ends[ends.length - 1] || 0) + seconds(stage.duration));
  return ends;
}

// The stage the running scenario is in, as a tag value.
export function stageNow(ends) {
  const elapsed = (Date.now() - exec.scenario.startTime) / 1000;
  const at = ends.findIndex((end) => elapsed < end);
  return String(at < 0 ? ends.length - 1 : at);
}

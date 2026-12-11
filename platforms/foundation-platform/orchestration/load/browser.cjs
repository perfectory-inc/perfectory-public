// The browser beside a load test (root ADR-0649 PR B; checks.load.browser in config/aws-platform.contract.json and
// browser in config/load-test.contract.json). It runs in the load task's second container, Microsoft's Playwright image
//   mcr.microsoft.com/playwright:v1.66.0-noble@sha256:34fd38488e4367bb217f88795119f8f07eb2822ee8684d7f24d3430945319bbe
// with the same version of the package beside it, and reads one argument: the plan the check runner wrote
// (orchestration/dagster/aws/prod_check.py browser_plan). It holds no host and no number of its own.
//
// From plan.start_at_ms to plan.end_at_ms it opens the map page and takes the journey's steps with the mouse, one after
// another, and writes one row per step to plan.out/rows.jsonl: the step's name, the stage it began in, the milliseconds
// from the action to the last answer of ours it waited for (plan.watch: no request of ours open for settle_ms after
// it), how many it waited for, and whether it settled with every answer one of plan.expected_statuses. A video of the
// whole at half size and two traces (a look of the first stage and one of the last; screenshots, no DOM snapshots) go
// beside the rows; done.json ends it.
"use strict";

const fs = require("fs");
const path = require("path");
const { chromium } = require("playwright");

const plan = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const rowsPath = path.join(plan.out, "rows.jsonl");

// The renderers the web app's own Naver SDK probe refuses (apps/web/tests/probes/naver-sdk.probe.ts).
const SOFTWARE_RENDERER = /SwiftShader|llvmpipe|softpipe|lavapipe|\bWARP\b|Microsoft Basic Render Driver|\bsoftware\b/i;

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, Math.max(0, ms)));
}

function between(low, high) {
  return low + Math.random() * (high - low);
}

// The stage a moment falls in, as the k6 script counts them (its index in the scenario's stages).
function stageAt(now) {
  const elapsed = now - plan.start_at_ms;
  const at = plan.stage_ends_ms.findIndex((end) => elapsed < end);
  return String(at < 0 ? plan.stage_ends_ms.length - 1 : at);
}

async function main() {
  fs.mkdirSync(plan.out, { recursive: true });
  // The full Chromium build (new headless): the map's WebGL layers do not start in the headless shell.
  const browser = await chromium.launch({ channel: "chromium" });
  const context = await browser.newContext({
    viewport: plan.viewport,
    // Half the viewport's size: a quarter of the bytes for a run of many minutes.
    recordVideo: { dir: path.join(plan.out, "video"), size: { width: plan.viewport.width / 2, height: plan.viewport.height / 2 } },
  });
  // A trace holds every answer's body: one look of the first stage and one of the last (the start and the peak),
  // each its own chunk and file, not the whole run.
  await context.tracing.start({ screenshots: true, snapshots: false });
  const lastStage = String(plan.stage_ends_ms.length - 1);
  const traced = new Set();
  const page = await context.newPage();
  // The map's vector layer (Naver's GL backend) starts only on a hardware WebGL renderer: on a software one (a
  // Fargate task has no GPU) the base map draws and our layer never asks for a tile, so every step would time nothing.
  // 2026-12-11 (W139): the ramp's browser ran 16 looks on Fargate with no request of ours. It ends here instead.
  const renderer = await page.evaluate(() => {
    const gl = document.createElement("canvas").getContext("webgl");
    const info = gl && gl.getExtension("WEBGL_debug_renderer_info");
    return gl && info ? String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)) : null;
  });
  if (!renderer || SOFTWARE_RENDERER.test(renderer)) {
    throw new Error("no hardware WebGL renderer (" + (renderer || "none") + "): the map's vector layer does not start");
  }

  // Our requests still open, the moment the last one opened or closed, how many a step asked, and how many failed or
  // answered a status no kind expects.
  const open = new Set();
  let lastChange = 0;
  let asked = 0;
  let refused = 0;
  const ours = (url) => plan.watch.some((prefix) => url.startsWith(prefix));
  page.on("request", (request) => {
    if (!ours(request.url())) return;
    open.add(request);
    asked++;
    lastChange = Date.now();
  });
  const closed = (request) => {
    if (open.delete(request)) lastChange = Date.now();
  };
  page.on("requestfinished", closed);
  page.on("requestfailed", (request) => {
    // A tile the map no longer wants (it moved on) is cancelled, not refused.
    const cancelled = /ERR_ABORTED/.test((request.failure() || {}).errorText || "");
    if (open.has(request) && !cancelled) refused++;
    closed(request);
  });
  page.on("response", (response) => {
    if (ours(response.url()) && !plan.expected_statuses.includes(response.status())) refused++;
  });

  // Quiet: nothing of ours open, and nothing opened or closed for settle_ms since the action ended.
  async function settled(acted) {
    while (Date.now() - acted < plan.step_timeout_ms) {
      if (open.size === 0 && Date.now() - Math.max(lastChange, acted) >= plan.settle_ms) return true;
      await sleep(50);
    }
    return false;
  }

  async function step(name, action) {
    const began = Date.now();
    const row = { step: name, stage: stageAt(began), at: began };
    refused = 0;
    asked = 0;
    try {
      // An action of several moves pauses between them (a map animates each zoom): the pauses are not waiting.
      const paused = (await action()) || 0;
      const acted = Date.now();
      const quiet = await settled(acted);
      // The step ends with the last of our answers it waited for (or with the action, when it asked nothing).
      row.ms = (quiet ? Math.max(lastChange, acted) : Date.now()) - began - paused;
      row.requests = asked;
      row.ok = quiet && refused === 0;
    } catch (error) {
      row.ms = Date.now() - began;
      row.ok = false;
      row.error = String(error).slice(0, 300);
    }
    fs.appendFileSync(rowsPath, JSON.stringify(row) + "\n");
  }

  // The map is the page's largest canvas; its centre is where the mouse acts, found once the page has opened.
  let centre = { x: plan.viewport.width / 2, y: plan.viewport.height / 2 };
  const findMap = async () => {
    const box = await page.evaluate(() => {
      let best = null;
      for (const canvas of document.querySelectorAll("canvas")) {
        const r = canvas.getBoundingClientRect();
        if (!best || r.width * r.height > best.width * best.height) best = { x: r.x, y: r.y, width: r.width, height: r.height };
      }
      return best;
    });
    if (box && box.width > 0) centre = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  };
  const actions = {
    // The map's layers start a while after the page (its SDK, then the manifest): the step waits for our first request.
    open: async () => {
      await page.goto(plan.url, { waitUntil: "domcontentloaded" });
      const began = Date.now();
      while (asked === 0 && Date.now() - began < plan.step_timeout_ms) await sleep(50);
      if (asked === 0) throw new Error("the map asked nothing of ours within " + plan.step_timeout_ms + " ms");
    },
    // (the map's centre is found after the open step settles: see the loop)
    zoom: async () => {
      for (let i = 0; i < plan.zoom_in; i++) {
        await page.mouse.dblclick(centre.x, centre.y);
        if (i < plan.zoom_in - 1) await sleep(plan.settle_ms);
      }
      return (plan.zoom_in - 1) * plan.settle_ms;
    },
    pan: async () => {
      const distance = plan.viewport.width * plan.pan_share * (Math.random() < 0.5 ? -1 : 1);
      await page.mouse.move(centre.x, centre.y);
      await page.mouse.down();
      await page.mouse.move(centre.x + distance, centre.y, { steps: 10 });
      await page.mouse.up();
    },
    click: async () => {
      await page.mouse.click(centre.x, centre.y);
    },
    zoom_out: async () => {
      await page.mouse.move(centre.x, centre.y);
      for (let i = 0; i < plan.zoom_out_levels; i++) {
        await page.mouse.wheel(0, 120);
        if (i < plan.zoom_out_levels - 1) await sleep(plan.settle_ms);
      }
      return (plan.zoom_out_levels - 1) * plan.settle_ms;
    },
  };

  await sleep(plan.start_at_ms - Date.now());
  let looks = 0;
  // The look ends at the scenario's end, or when the runner says k6 has ended (plan.stop).
  const over = () => Date.now() >= plan.end_at_ms || fs.existsSync(plan.stop);
  while (!over()) {
    const stage = stageAt(Date.now());
    const tracing = (stage === "0" || stage === lastStage) && !traced.has(stage);
    if (tracing) {
      traced.add(stage);
      await context.tracing.startChunk({ title: "stage " + stage });
    }
    for (const [key, name] of plan.steps) {
      if (over()) break;
      await step(name, actions[key]);
      if (key === "open") await findMap();
      await sleep(between(plan.think_seconds[0], plan.think_seconds[1]) * 1000);
    }
    if (tracing) await context.tracing.stopChunk({ path: path.join(plan.out, "trace-stage-" + stage + ".zip") });
    looks++;
  }

  await context.tracing.stop();
  await context.close();
  await browser.close();
  return looks;
}

main()
  .then((looks) => fs.writeFileSync(path.join(plan.out, "done.json"), JSON.stringify({ looks })))
  .catch((error) => {
    fs.mkdirSync(plan.out, { recursive: true });
    fs.writeFileSync(path.join(plan.out, "done.json"), JSON.stringify({ error: String(error).slice(0, 1000) }));
    // The browser is still open when a step of the start threw: it would keep the process alive.
    process.exit(1);
  });

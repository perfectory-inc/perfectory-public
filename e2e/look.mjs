// Which of the site's own addresses answer a browser on GitHub's machine: counts by host and status alone.
import { chromium, devices } from "@playwright/test";

const site = `https://${process.env.WEB_HOST}`;
const browser = await chromium.launch({ channel: "chrome", args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
for (const [name, path] of [["map", "/listings"], ["near", "/listings?map=36.5,127.26,15"]]) {
  const page = await (await browser.newContext({ ...devices["Desktop Chrome"], locale: "ko-KR" })).newPage();
  const seen = {};
  const failed = {};
  const count = (into, key) => {
    into[key] = (into[key] ?? 0) + 1;
  };
  page.on("response", (answer) => {
    const url = new URL(answer.url());
    if (url.protocol.startsWith("http")) count(seen, `${url.hostname}${url.pathname.split("/").slice(0, 3).join("/").slice(0, 24)} ${answer.status()}`);
  });
  page.on("requestfailed", (asked) => count(failed, `${new URL(asked.url()).hostname} ${asked.failure()?.errorText}`));
  page.on("request", (asked) => {
    if (asked.url().endsWith("/api/faults")) console.log("   told", asked.postData()?.slice(0, 400));
  });
  const from = Date.now();
  try {
    const answer = await page.goto(site + path, { waitUntil: "load", timeout: 60_000 });
    const loaded = Date.now() - from;
    await page.waitForTimeout(8_000);
    console.log(`== ${name}: ${answer?.status()} in ${loaded} ms, now at ${new URL(page.url()).hostname}${new URL(page.url()).pathname}`);
    console.log(`   headings ${await page.getByRole("heading").count()}, canvases ${await page.locator("canvas").count()}, title ${await page.title()}`);
  } catch (error) {
    console.log(`== ${name}: ${String(error).split("\n")[0]}`);
  }
  console.log("   answered", JSON.stringify(seen));
  console.log("   failed", JSON.stringify(failed));
}
await browser.close();

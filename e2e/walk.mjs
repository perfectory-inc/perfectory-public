// The ways a person comes in, walked in a browser over the site itself once a deploy is out (edge-probe-after-deploy.yml):
// looking around, and the members' and the staff's sign-in up to the page that asks for the password. The edge probe
// reads the same ways without a browser (infra/aws/edge-probe/walk.py), so a screen that is served whole and then breaks
// is seen here alone. Nothing is written and nobody signs in.
//
// What it prints is public: times, counts and its own words, never what a page or an address says.
// The machine is borrowed and is as fast as it happens to be: its times are written down and fail nothing.
import { chromium, devices, expect } from "@playwright/test";

const { WEB_HOST, API_HOST, CONSOLE_HOST, WALK_BROWSER } = process.env;
const site = `https://${WEB_HOST}`;

/** One step of a way in. It fails by its own name: the browser's words quote the page and its address. */
async function step(name, does) {
  try {
    return await does();
  } catch (error) {
    throw new Error(`${name} (${error.name})`);
  }
}

/** Looking around: the first screen, the listing the list says first, and its land, found by a search. */
async function browse(page) {
  const from = Date.now();
  const since = () => Date.now() - from;
  const asked = [];
  page.on("request", (request) => asked.push(request));
  // Cards with nothing on them stand there until the listings have come.
  const listing = page.locator(".press-card").filter({ hasText: /매매|임대|전세|월세/ }).first();
  await step("the first screen opens", () => page.goto(site, { waitUntil: "commit" }));
  await step("the first listing shows", () => listing.waitFor());
  const shown = since();
  const before = await Promise.all(asked.map((request) => request.sizes().then((size) => size.responseBodySize, () => 0)));
  const bytes = before.reduce((all, one) => all + one, 0);
  const painted = await page.evaluate(() => performance.getEntriesByName("first-contentful-paint")[0]?.startTime ?? 0);
  console.log(`browse: first paint ${Math.round(painted)} ms, first listing ${shown} ms after ${before.length} requests and ${Math.round(bytes / 1024)} kB`);

  const address = await step("the listings say where they are", async () => {
    const { items } = await (await page.request.get(`https://${API_HOST}/v1/listings`)).json();
    return items.find((one) => one.address).address;
  });
  // The server may draw the list before the page listens: a press that came too early is pressed again.
  await step("the first listing opens", () =>
    expect(async () => {
      await listing.click();
      await page.getByRole("region", { name: /(매매|임대|전세|월세)$/ }).waitFor({ timeout: 5_000 });
    }).toPass({ timeout: 60_000 }),
  );
  const land = page.getByRole("region", { name: "필지", exact: true });
  await step("a search finds its land", async () => {
    await page.getByRole("combobox").first().fill(address);
    await page.getByRole("option").first().click();
  });
  const opened = since();
  await step("its land says its official price", () => land.getByText("공시지가").first().waitFor());
  console.log(`browse: the land's first words ${since() - opened} ms after it was picked`);
}

/** A member's sign-in, by the site's own page: it comes back asking only when the members' service takes the request. */
async function signIn(page) {
  await step("the site's sign-in asks for the password", async () => {
    await page.goto(`${site}/login`, { waitUntil: "commit" });
    await page.waitForURL((url) => url.host === WEB_HOST && url.searchParams.has("authRequest"), { waitUntil: "commit" });
    await page.getByLabel("비밀번호", { exact: true }).fill("");
  });
}

/** The staff's door, up to the login server's page. */
async function staff(page) {
  await step("the console's door leads to the login page", async () => {
    await page.goto(`https://${CONSOLE_HOST}/auth/login`, { waitUntil: "commit" });
    await page.locator('input[name="loginName"]').fill("");
  });
}

let failed = false;
const browser = await chromium.launch(WALK_BROWSER ? { executablePath: WALK_BROWSER } : { channel: "chrome" });
const ways = Object.entries({ browse, sign_in: signIn, staff }).map(async ([name, way]) => {
  const page = await browser.newPage({ ...devices["Desktop Chrome"], locale: "ko-KR" });
  page.setDefaultTimeout(60_000);
  // What breaks here is this walk's to tell: told to the site, it would ring as a visitor's.
  await page.route("**/api/faults", (route) => route.fulfill({ status: 204 }));
  try {
    await way(page);
    console.log(`${name}: opened`);
  } catch (error) {
    console.log(`${name}: FAILED: ${error.message}`);
    failed = true;
  }
});
await Promise.all(ways);
// The browser ends with this program: closing it waits half a minute for the map.
process.exit(failed ? 1 : 0);

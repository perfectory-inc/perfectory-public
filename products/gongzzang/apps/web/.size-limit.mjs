import { readFileSync } from "node:fs";

// What each route makes a browser load first: `next build` names those chunks itself. The total of all chunks was
// limited before; it grows with every screen, whoever opens it, so the limit was raised seven times in three days.
const routes = JSON.parse(readFileSync(".next/diagnostics/route-bundle-stats.json", "utf8"));
if (routes.length === 0) throw new Error("next build listed no routes: nothing would be checked");

// Sizes only, through @size-limit/file. The app preset also measured run time in headless Chrome
// (estimo -> puppeteer -> extract-zip, which has two unfixed advisories) and every check disabled that.
const ROUTE_LIMIT = "360 KB";
// A route with no code of its own: what the root layout and Next put on every page.
const SHARED_ROUTE = "/_not-found";
const SHARED_LIMIT = "240 KB";

export default routes.map(({ route, firstLoadChunkPaths }) => ({
  name: route,
  path: firstLoadChunkPaths.map((path) => path.replaceAll("\\", "/")),
  limit: route === SHARED_ROUTE ? SHARED_LIMIT : ROUTE_LIMIT,
  gzip: true,
}));

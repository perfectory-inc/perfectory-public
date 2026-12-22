// Sizes only, through @size-limit/file. The app preset also measured run time in headless Chrome
// (estimo -> puppeteer -> extract-zip, which has two unfixed advisories) and every check disabled that.
// 455: direct listings (lister choice, business claim) took main from 447.8 to about 451.3.
// 465: identity verification (popup, return page, the sign-up and next-login identity steps) took main from 454.0 to 461.4.
// 470: the certificate photo's upload (shrink, base64, the reading filling the claim) took main to 465.3.
// 475: the office invite (join page, invite card, the representative's members list) took main to 470.3.
// 480: the title deed upload before a direct listing goes to review (dialog, 법인등록번호) took main to 475.2.
// 485: a signed-in page reloads itself when its session ended (lib/api.ts, about 0.5) took main past 480 (480.5).
const PRODUCTION_BUNDLE_LIMIT = "485 KB";
const TURBOPACK_RUNTIME_LIMIT = "20 KB";

const productionBundleCheck = {
  name: "production bundle (all JS chunks, gzipped)",
  path: ".next/static/chunks/*.js",
  limit: PRODUCTION_BUNDLE_LIMIT,
  gzip: true,
};

const turbopackRuntimeCheck = {
  name: "production bundle (turbopack runtime)",
  path: ".next/static/chunks/turbopack-*.js",
  limit: TURBOPACK_RUNTIME_LIMIT,
  gzip: true,
};

export default process.env.GONGZZANG_BAZEL_SIZE_LIMIT === "1"
  ? [productionBundleCheck]
  : [productionBundleCheck, turbopackRuntimeCheck];

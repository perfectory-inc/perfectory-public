// Round 2 of the load test (config/load-test.contract.json, the flows whose script is this file): one AWS service a
// scenario, read as its callers read it, on a step ramp whose break stage sets that service's cpu_target_percent
// (aws-platform scaling). Every number and every host comes from the contracts: the API edge's hostname
// (aws-platform api_edge), its load token's header (r2-connections visitor_rate_limit), the scenario's shape and the
// SLO. Nothing a look asks is written here: boxes are drawn in the sampling box, names, places and tables are read
// from what is served.
//
// The check runner (orchestration/foundation_dagster/prod_check.py, check load-test) runs it as read-paths.js, with
// LOAD_TOKENS (the API edge's token: the edge does not count the run) and, for the catalog flow, CATALOG_URI,
// CATALOG_WAREHOUSE and CATALOG_TOKEN (the checks' reader principal) and, for the login flow, IDENTITY_LOAD (the load
// test's machine users' clients and the token endpoint, aws-platform identity.load_test) and, for the login page flow,
// SIGN_IN_APP (the issuer and the member app's client id and redirect, the sign-in probe's parameter) and, for the
// signed-in Gongzzang flow, GONGZZANG_LOAD (the site, the load members' login names and password and the
// site's Access service token) and LOAD_TOKENS.gongzzang_app (the site's load token). handleSummary
// writes the metrics, whether the SLO held and each stage's window (UTC), which the runner prints beside the services'
// and the database's CloudWatch metrics over the run (load-test watch).
import crypto from "k6/crypto";
import encoding from "k6/encoding";
import exec from "k6/execution";
import http from "k6/http";
import { Counter, Rate, Trend } from "k6/metrics";
import { group, sleep } from "k6";
import { stageEnds as endsOf, stageNow } from "./stages.js";

const load = JSON.parse(open("../../config/load-test.contract.json"));
const platform = JSON.parse(open("../../config/aws-platform.contract.json"));
const connections = JSON.parse(open("../../config/r2-connections.contract.json"));

const SCENARIO = __ENV.SCENARIO;
const scenario = load.scenarios[SCENARIO];
if (scenario === undefined) throw new Error("SCENARIO is not one of the contract's scenarios");
const flow = load.flows[scenario.flow];
if (flow.script !== "services.js") throw new Error("the scenario's flow is not this script's");
const kind = flow.kind;
const slo = load.slo.kinds[kind];

const api = "https://" + platform.api_edge.hostname;
const apiHeaders = { Accept: "application/json" };
const apiToken = JSON.parse(__ENV.LOAD_TOKENS || "{}").api_edge;
if (apiToken) apiHeaders[connections.visitor_rate_limit.load_token_header] = apiToken;
const catalogHeaders = { Accept: "application/json", Authorization: "Bearer " + __ENV.CATALOG_TOKEN };
const identity = JSON.parse(__ENV.IDENTITY_LOAD || "null");
const signIn = JSON.parse(__ENV.SIGN_IN_APP || "null");
const gongzzang = JSON.parse(__ENV.GONGZZANG_LOAD || "null");
// Every site request: the site's Access service token (Cloudflare Access's service token headers) and its load token.
const siteHeaders = gongzzang === null ? {} : { "CF-Access-Client-Id": gongzzang.access.client_id, "CF-Access-Client-Secret": gongzzang.access.client_secret };
const siteToken = JSON.parse(__ENV.LOAD_TOKENS || "{}").gongzzang_app;
// The screens' flow stands under the site's limits as its members do.
if (siteToken && scenario.flow !== "gongzzang_stream") siteHeaders[connections.visitor_rate_limit.load_token_header] = siteToken;

// One grey pixel, the same file each run: the photo store keeps one under its bytes' key.
const PHOTO = encoding.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNoAAAAggCBd81ytgAAAABJRU5ErkJggg==");
// What a member is signed in with, whichever flow signs them in.
const signedIn = load.flows.gongzzang_member;
const STANDING = "/api/platform/v1/me/standing";
// A business nobody represents.
const NO_BUSINESS = "00000000-0000-7000-8000-000000000000";
// A conversation nobody has.
const NO_TALK = NO_BUSINESS;
// What a load member keeps to send again, the same each run.
const KEPT = JSON.stringify({ texts: ["합성 회원이 자주 쓰는 말"] });

const stageEnds = endsOf(scenario);
const stepOk = new Rate("step_ok");
const vusActive = new Trend("vus_active");
const looksStarted = new Counter("looks_started");
const streamRefused = new Rate("stream_refused");
const streamCut = new Rate("stream_cut");
// From a screen's connecting to its reads answered.
const caughtUp = new Trend("caught_up_ms");
// From all screens' being cut off together to one's hearing again, and whether it then had to read everything.
const back = new Trend("back_ms");
const readAgain = new Rate("read_again");

// The SLO and the abort, from the contract alone; per stage, each request kind's latency and failures and each step's
// wall time, so the summary reads stage by stage (k6 sums a tag only for a sub-metric a threshold declares).
const thresholds = {
  http_req_failed: [{ threshold: "rate<" + load.slo.abort_error_rate, abortOnFail: true, delayAbortEval: load.slo.abort_after }],
  ["http_req_duration{kind:" + kind + "}"]: ["p(95)<" + slo.p95_ms, "p(99)<" + slo.p99_ms],
  ["http_req_failed{kind:" + kind + "}"]: ["rate<" + load.slo.error_rate],
};
if (scenario.flow === "gongzzang_stream") {
  const stop = { abortOnFail: true, delayAbortEval: flow.abort_after };
  thresholds.stream_refused = [Object.assign({ threshold: "rate<" + flow.refused_rate }, stop)];
  thresholds.back_ms = ["max<" + (flow.back_within_seconds + flow.back_slack_seconds) * 1000];
  thresholds.read_again = ["rate<" + flow.cut_rate];
  thresholds.stream_cut = ["rate<" + flow.cut_rate, Object.assign({ threshold: "rate<" + flow.abort_cut_rate }, stop)];
  thresholds["http_req_duration{kind:" + kind + "}"].push(Object.assign({ threshold: "p(95)<" + flow.abort_p95_ms }, stop));
}
for (const [stage] of stageEnds.entries()) {
  if (scenario.flow === "gongzzang_stream") {
    thresholds["stream_refused{stage:" + stage + "}"] = ["rate>=0"];
    thresholds["stream_cut{stage:" + stage + "}"] = ["rate>=0"];
    thresholds["caught_up_ms{stage:" + stage + "}"] = ["max>=0"];
  }
  thresholds["http_req_duration{kind:" + kind + ",stage:" + stage + "}"] = ["max>=0"];
  thresholds["http_req_failed{kind:" + kind + ",stage:" + stage + "}"] = ["rate>=0"];
  for (const name of Object.values(flow.steps)) {
    thresholds["group_duration{group:::" + name + ",stage:" + stage + "}"] = ["max>=0"];
    thresholds["step_ok{step:" + name + ",stage:" + stage + "}"] = ["rate>=0"];
  }
  thresholds["vus_active{stage:" + stage + "}"] = ["max>=0"];
  thresholds["looks_started{stage:" + stage + "}"] = ["count>=0"];
}

const shape = Object.assign({}, scenario, { exec: scenario.flow });
for (const own of ["round", "instances", "flow", "budget_requests", "size", "beside", "typing", "saying", "cut_at", "egress"]) delete shape[own];
const scenarios = { [SCENARIO]: shape };
if (scenario.beside) scenarios.beside = Object.assign({ exec: "beside_the_talk" }, scenario.beside);
for (const [nth, each] of (scenario.typing || []).entries())
  scenarios["typing_" + nth] = Object.assign({ exec: "typing_in_a_talk", executor: "constant-arrival-rate", timeUnit: "3s", preAllocatedVUs: 50, maxVUs: 700 }, each);
if (scenario.saying) scenarios.saying = Object.assign({ exec: "saying_in_a_talk" }, scenario.saying);

export const options = {
  scenarios,
  thresholds,
  setupTimeout: "5m",
  summaryTrendStats: ["avg", "min", "med", "p(90)", "p(95)", "p(99)", "max"],
  userAgent: "perfectory-load-test/" + load.schema_version,
  discardResponseBodies: true,
};

// This instance's share of the scenario's budget, in looks of the flow's mean size: past it the instance stops itself.
const instances = Number(__ENV.INSTANCES || scenario.instances);
const iterationCeiling = Math.floor((scenario.budget_requests / instances - flow.setup_requests) / flow.mean_requests_per_iteration);

function begin() {
  if (exec.instance.iterationsCompleted >= iterationCeiling) exec.test.abort("budget_requests reached");
  exec.vu.metrics.tags.stage = stageNow(stageEnds);
  vusActive.add(exec.instance.vusActive);
  looksStarted.add(1);
}

function between(low, high) {
  return low + Math.random() * (high - low);
}

function pick(list, count) {
  const left = list.slice();
  const chosen = [];
  while (chosen.length < count && left.length > 0) chosen.push(left.splice(Math.floor(Math.random() * left.length), 1)[0]);
  return chosen;
}

// A request of this flow's kind (or a setup read, kind setup), its body kept only when the look reads it.
function request(url, headers, what, read, setup, method = "GET", body = null) {
  return [method, url, body, {
    headers,
    tags: { kind: setup ? "setup" : kind, name: what },
    responseType: read ? "text" : "none",
    redirects: 0,
    responseCallback: http.expectedStatuses(...(setup ? [200] : slo.expected_statuses)),
  }];
}

// One step of a look: its requests together, as one group, and whether every answer was an expected one.
function step(name, requests) {
  let answers = [];
  group(name, () => {
    answers = http.batch(requests);
  });
  stepOk.add(answers.every((answer) => slo.expected_statuses.indexOf(answer.status) >= 0), { step: name });
  return answers;
}

function json(answer) {
  try {
    return answer.status === 200 && answer.body ? JSON.parse(answer.body) : null;
  } catch (error) {
    return null;
  }
}

function read(url, headers, what) {
  const [answer] = http.batch([request(url, headers, what, true, true)]);
  const body = json(answer);
  if (body === null) throw new Error(what + " answered " + answer.status);
  return body;
}

export function setup() {
  const data = {};
  if (scenario.flow === "data_read") {
    // The names and centres a look asks: the children of up to setup_parents top regions.
    const top = read(api + "/v1/regions", apiHeaders, "setup regions").regions;
    data.children = [];
    for (const parent of pick(top, flow.setup_parents)) {
      const children = read(api + "/v1/regions?parent=" + encodeURIComponent(parent.code), apiHeaders, "setup region children").regions;
      for (const child of children) if (child.lat !== null && child.lon !== null) data.children.push({ code: child.code, name: child.name, lat: child.lat, lon: child.lon });
    }
    if (data.children.length === 0) throw new Error("no region has children with a centre");
  }
  if (scenario.flow === "catalog_read") {
    // The tables a look loads: the tables of up to setup_namespaces of the warehouse's namespaces.
    const base = __ENV.CATALOG_URI + "/v1/";
    const prefix = read(base + "config?warehouse=" + encodeURIComponent(__ENV.CATALOG_WAREHOUSE), catalogHeaders, "setup config").overrides.prefix;
    const namespaces = read(base + prefix + "/namespaces", catalogHeaders, "setup namespaces").namespaces;
    data.tables = [];
    for (const namespace of pick(namespaces, flow.setup_namespaces)) {
      const path = base + prefix + "/namespaces/" + encodeURIComponent(namespace.join("\u001f")) + "/tables";
      for (const table of read(path, catalogHeaders, "setup tables").identifiers) data.tables.push(path + "/" + encodeURIComponent(table.name));
    }
    if (data.tables.length === 0) throw new Error("the warehouse has no table");
  }
  if (scenario.flow === "identity_login" && !(identity && identity.clients.length > 0)) throw new Error("IDENTITY_LOAD holds no client");
  if (scenario.flow === "login_page" && !(signIn && signIn.issuer && signIn.client_id && signIn.redirect_uri)) throw new Error("SIGN_IN_APP names no app");
  if (scenario.flow === "gongzzang_member") {
    if (!(gongzzang && gongzzang.members.length > 0)) throw new Error("GONGZZANG_LOAD names no load member");
    const answers = requiredTerms();
    // One member signs in and out first, so the sign-ins the looks use hold that member's second.
    const [first] = gongzzang.members;
    signOutMember(signInMember(first, answers));
    data.sessions = gongzzang.members.map((member) => signInMember(member, answers));
    listAsMember(data.sessions[0]);
    talkAsMember(data.sessions[0]);
  }
  if (scenario.flow === "gongzzang_stream") {
    if (!(gongzzang && gongzzang.members.length > 0)) throw new Error("GONGZZANG_LOAD names no load member");
    const answers = requiredTerms();
    data.sessions = gongzzang.members.map((member) => signInMember(member, answers));
    hearsAtOnce(data.sessions[0]);
    // many.sh makes them once these members are.
    data.talks = data.sessions.map((session) => {
      const headers = Object.assign({ Accept: "application/json", Cookie: session }, siteHeaders);
      for (let tries = 0; tries < 60; tries += 1) {
        const ids = read(gongzzang.site + signedIn.member_talks, headers, "setup talks").items.map((each) => each.conversation_id);
        const loud = ids.find((id) => id.startsWith("aaaaaaaa")), silent = ids.find((id) => id.startsWith("bbbbbbbb"));
        if (loud && silent) return { loud, silent };
        sleep(2);
      }
      throw new Error("a load member has no talk");
    });
  }
  data.started_ms = Date.now();
  return data;
}

// The answers to the current terms every member must have given.
function requiredTerms() {
  const terms = read(api + "/v1/terms", apiHeaders, "setup terms");
  return terms.filter((each) => signedIn.required_terms.indexOf(each.kind) >= 0).map((each) => ({ terms_id: each.terms_id, given: true }));
}

// One setup request of the sign-in, its body read: a redirect is an answer here.
function signInStep(method, url, body, headers, jar, what) {
  const answer = http.request(method, url, body, {
    headers, jar, redirects: 0, responseType: "text", tags: { kind: "setup", name: what },
    responseCallback: http.expectedStatuses(200, 201, 204, 302, 303, 307),
  });
  if (answer.status >= 400 || answer.status === 0) throw new Error(what + " answered " + answer.status);
  return answer;
}

// A load member signed in as a member signs in, through the site's own login form, and their consent to the required
// terms: the site's Cookie header of the session it set.
function signInMember(member, answers) {
  const jar = new http.CookieJar();
  const start = signInStep("POST", gongzzang.site + "/api/auth/login", null, siteHeaders, jar, "setup sign-in start");
  const authorize = signInStep("GET", start.headers.Location, null, { Accept: "text/html" }, jar, "setup authorize");
  const authRequest = (/[?&]authRequest=([^&]+)/.exec(authorize.headers.Location || "") || [])[1];
  if (authRequest === undefined) throw new Error("the authorize named no auth request");
  const form = { authRequest: decodeURIComponent(authRequest), loginName: member, password: gongzzang.password };
  const callback = signInStep("POST", gongzzang.site + "/api/auth/sign-in", form, siteHeaders, jar, "setup sign-in").headers.Location || "";
  // A refused sign-in goes back to the form with its reason; the site's headers go to the site alone.
  if (!callback.startsWith(gongzzang.site + "/")) throw new Error("the sign-in was refused: " + ((/[?&]error=([a-z_]+)/.exec(callback) || [])[1] || "no callback"));
  signInStep("GET", callback, null, siteHeaders, jar, "setup callback");
  const cookies = Object.entries(jar.cookiesForURL(gongzzang.site)).map(([name, values]) => name + "=" + values[0]).join("; ");
  const answered = Object.assign({ "Content-Type": "application/json", Origin: gongzzang.site }, siteHeaders);
  // The site asks this first of whoever signs in, and at that first look a load member becomes a member.
  signInStep("GET", gongzzang.site + STANDING, null, Object.assign({ Accept: "application/json" }, siteHeaders), jar, "setup standing");
  for (const answer of answers) signInStep("POST", gongzzang.site + "/api/platform/v1/me/consents", JSON.stringify(answer), answered, jar, "setup consent");
  const list = signInStep("GET", gongzzang.site + signedIn.member_list, null, Object.assign({ Accept: "application/json" }, siteHeaders), jar, "setup member list");
  if (!(JSON.parse(list.body).items.length > 0)) throw new Error("a signed-in member's list holds no listing");
  return cookies;
}

// Signs a member out as the site's button does. The cookie as it was before must open nothing after: a sign-out that only
// takes the cookie from the browser leaves a session anyone with a copy still has. The site has the issuer end its own
// session too, and sends the browser to the issuer's page when that did not.
function signOutMember(cookies) {
  const jar = new http.CookieJar();
  const held = Object.assign({ Accept: "application/json", Cookie: cookies }, siteHeaders);
  // The site's own relay says 401 to a session that is over; a page's address would send it to sign in.
  const mine = gongzzang.site + STANDING;
  signInStep("GET", mine, null, held, jar, "setup read before sign-out");
  const back = signInStep("POST", gongzzang.site + "/api/auth/logout", null, held, jar, "setup sign-out").headers.Location;
  if (back !== "/") throw new Error("the issuer did not end its session");
  const after = http.get(mine, {
    headers: held, jar: new http.CookieJar(), redirects: 0, tags: { kind: "setup", name: "setup read after sign-out" }, responseCallback: http.expectedStatuses(401),
  });
  if (after.status !== 401) throw new Error("a signed-out session's cookie answered " + after.status + ", not 401");
}

export function listing_read() {
  begin();
  const [west, south, east, north] = load.sampling.bbox;
  const [shallowest, deepest] = flow.tile_zooms;
  const zoom = Math.floor(between(shallowest, deepest + 1));
  // The Web Mercator tile over the point.
  const latitude = (between(south, north) * Math.PI) / 180;
  const x = Math.floor(((between(west, east) + 180) / 360) * 2 ** zoom);
  const y = Math.floor(((1 - Math.asinh(Math.tan(latitude)) / Math.PI) / 2) * 2 ** zoom);
  const [page] = step(flow.steps.list, [
    request(api + "/v1/listings?page_size=" + flow.page_limit, apiHeaders, "listings", true),
    request(api + "/v1/listings/tiles/" + [zoom, x, y].join("/"), apiHeaders, "listing tile"),
  ]);
  const chosen = pick((json(page) || { items: [] }).items, flow.details_per_list);
  if (chosen.length === 0) return;
  step(flow.steps.detail, chosen.map(({ listing }) => request(api + "/v1/listings/" + encodeURIComponent(listing.listing_id), apiHeaders, "listing")));
}

export function data_read(data) {
  begin();
  const [child] = pick(data.children, 1);
  const query = "q=" + encodeURIComponent(child.name) + "&lat=" + child.lat + "&lon=" + child.lon + "&limit=" + flow.search_limit;
  const [found] = step(flow.steps.search, [request(api + "/v1/search?" + query, apiHeaders, "search", true)]);
  step(flow.steps.regions, [request(api + "/v1/regions?parent=" + encodeURIComponent(child.code), apiHeaders, "regions")]);
  const answer = json(found) || { groups: [], lots: [] };
  const places = answer.groups.flatMap((entry) => entry.hits).concat(answer.lots).map((hit) => hit.place_id).filter(Boolean);
  const [place] = pick(places, 1);
  if (place === undefined) return;
  group(flow.steps.place, () => {
    const [opened] = http.batch([request(api + "/v1/places/" + encodeURIComponent(place), apiHeaders, "place", true)]);
    const code = (json(opened) || {}).current_code;
    const answers = [opened];
    if (/^\d{19}$/.test(code || "")) answers.push(http.batch([request(api + "/v1/places:lookup?pnu=" + code, apiHeaders, "lookup")])[0]);
    stepOk.add(answers.every((each) => slo.expected_statuses.indexOf(each.status) >= 0), { step: flow.steps.place });
  });
}

export function catalog_read(data) {
  begin();
  step(flow.steps.load, pick(data.tables, flow.tables_per_look).map((url) => request(url, catalogHeaders, "load table")));
}

export function identity_login() {
  begin();
  // A virtual user keeps one client, as the benchmark gives each its own machine user. RFC 6749 2.3.1: each part
  // form-encoded before the Basic pair.
  const client = identity.clients[exec.vu.idInTest % identity.clients.length];
  const basic = encoding.b64encode(encodeURIComponent(client.client_id) + ":" + encodeURIComponent(client.client_secret));
  const headers = { Accept: "application/json", Authorization: "Basic " + basic, "Content-Type": "application/x-www-form-urlencoded" };
  const body = "grant_type=client_credentials&scope=" + encodeURIComponent(flow.scope);
  step(flow.steps.token, [request(identity.token_url, headers, "token", false, false, "POST", body)]);
}

export function login_page() {
  begin();
  // The authorize a browser sends for a public client (PKCE, RFC 7636); its answer redirects into the Login V2 page.
  const issuer = "https://" + signIn.issuer;
  const query = ["client_id=" + encodeURIComponent(signIn.client_id), "redirect_uri=" + encodeURIComponent(signIn.redirect_uri),
    "response_type=code", "scope=" + encodeURIComponent(flow.scope), "code_challenge=" + flow.pkce_challenge, "code_challenge_method=S256"];
  const [authorize] = step(flow.steps.authorize, [request(issuer + "/oauth/v2/authorize?" + query.join("&"), { Accept: "text/html" }, "authorize")]);
  const location = authorize.headers.Location || "";
  if (authorize.status !== 302 || location === "") return;
  // Login V2 answers its login page by redirecting within itself (307 to the login name page) before its 200.
  group(flow.steps.page, () => {
    let url = location;
    let answer = null;
    for (let hop = 0; hop <= flow.page_redirects && url !== ""; hop += 1) {
      [answer] = http.batch([request(url.startsWith("/") ? issuer + url : url, { Accept: "text/html" }, "login page")]);
      url = answer.status >= 300 && answer.status < 400 ? answer.headers.Location || "" : "";
    }
    stepOk.add(answer !== null && answer.status === 200, { step: flow.steps.page });
  });
}

// What a member does to list, up to the save: a photo put in the store through its signed address and confirmed, and a
// new listing refused for the one reason a load member has, a business it has no seat in. No listing is written.
function listAsMember(cookies) {
  // The site's relay takes a write from its own pages alone.
  const headers = Object.assign({ "Content-Type": "application/json", Cookie: cookies, Origin: gongzzang.site }, siteHeaders);
  const jar = new http.CookieJar();
  const photos = gongzzang.site + flow.member_photos;
  const file = JSON.stringify({ sha256: crypto.sha256(PHOTO, "hex"), media_type: "image/png", size_bytes: PHOTO.byteLength });
  const upload = JSON.parse(signInStep("POST", photos, file, headers, jar, "setup photo upload").body);
  signInStep("PUT", upload.url, PHOTO, upload.headers, jar, "setup photo put");
  const photo = JSON.parse(signInStep("POST", photos + "/" + upload.upload_id, null, headers, jar, "setup photo confirm").body);
  if (!photo.key) throw new Error("the confirmed photo has no key");
  const refused = http.post(gongzzang.site + flow.member_new_listing + NO_BUSINESS, "{}", {
    headers, jar, redirects: 0, responseType: "text", tags: { kind: "setup", name: "setup new listing" }, responseCallback: http.expectedStatuses(403),
  });
  if (refused.status !== 403 || JSON.parse(refused.body).code !== flow.new_listing_refusal) throw new Error("a new listing answered " + refused.status + ", not that its member has no seat in the business");
}

// What a member's conversations stand on, with nobody written to: the words kept to send again are read back as kept, the
// conversations are listed and searched, and one nobody has is not found.
function talkAsMember(cookies) {
  const headers = Object.assign({ "Content-Type": "application/json", Cookie: cookies, Origin: gongzzang.site }, siteHeaders);
  const jar = new http.CookieJar();
  const kept = gongzzang.site + flow.member_saved_replies;
  const talks = gongzzang.site + flow.member_talks;
  signInStep("PUT", kept, KEPT, headers, jar, "setup saved replies");
  const read = signInStep("GET", kept, null, headers, jar, "setup saved replies read").body;
  if (JSON.stringify(JSON.parse(read)) !== KEPT) throw new Error("the saved replies do not read as they were kept");
  signInStep("GET", talks, null, headers, jar, "setup conversations");
  signInStep("GET", talks + "?q=" + encodeURIComponent("합성"), null, headers, jar, "setup conversations found");
  const none = http.get(talks + "/" + NO_TALK, {
    headers, jar, redirects: 0, tags: { kind: "setup", name: "setup no conversation" }, responseCallback: http.expectedStatuses(404),
  });
  if (none.status !== 404) throw new Error("a conversation nobody has answered " + none.status + ", not 404");
}

export function member_read() {
  begin();
  step(flow.steps.terms, [request(api + "/v1/terms", apiHeaders, "terms"), request(api + "/v1/terms/versions", apiHeaders, "terms versions")]);
}

export function gongzzang_member(data) {
  begin();
  // A virtual user keeps one member's session, as a person keeps theirs.
  const headers = Object.assign({ Accept: "text/html", Cookie: data.sessions[exec.vu.idInTest % data.sessions.length] }, siteHeaders);
  step(flow.steps.page, [request(gongzzang.site + flow.member_page, headers, "member page")]);
  step(flow.steps.reads, [request(gongzzang.site + flow.member_read, Object.assign({}, headers, { Accept: "application/json" }), "member read")]);
}

function asMember(data) {
  return Object.assign({ Accept: "application/json", Cookie: data.sessions[exec.vu.idInTest % data.sessions.length] }, siteHeaders);
}

// The site gives a signed-in screen a pass, and the screen opens its stream with it at the API's edge.
function openStream(headers, timeout, heardTo) {
  const asked = Object.assign({ Origin: gongzzang.site }, headers);
  const [given] = http.batch([request(gongzzang.site + flow.member_pass, asked, "stream pass", true, false, "POST")]);
  const { pass } = json(given) || {};
  return ["GET", api + flow.stream + (heardTo ? "?last_event_id=" + heardTo : ""), null, {
    headers: Object.assign({}, apiHeaders, { Accept: "text/event-stream", Authorization: "Bearer " + pass }),
    tags: { kind: "stream", name: "conversation stream" }, responseType: "text", redirects: 0, timeout, responseCallback: http.expectedStatuses(200),
  }];
}

// One stream given up after first_look, whose status is then none: what had come by then came as it was sent.
function hearsAtOnce(cookies) {
  const [method, url, body, params] = openStream(Object.assign({ Cookie: cookies }, siteHeaders), flow.first_look);
  const heard = http.request(method, url, body, Object.assign(params, { tags: { kind: "setup", name: "setup first news" }, responseCallback: null }));
  if (!/^event: ?again$/m.test(heard.body || "") || !/^event: ?still$/m.test(heard.body)) throw new Error("the stream's first news and sign of life did not come within " + flow.first_look + " (" + (heard.status || heard.error_code) + ")");
}

// What one screen heard last, and when it was cut off with all the others.
let heardTo = "";
let cutOff = 0;

// One screen's connection, as packages/ui/news.ts keeps it: the stream, and what the screen reads when it hears for the
// first time. At the scenario's cut_at every stream open is given up at once, as when a server is replaced.
export function gongzzang_stream(data) {
  begin();
  const headers = asMember(data);
  const talks = gongzzang.site + signedIn.member_talks;
  const started = Date.now();
  const left = (scenario.cut_at || 0) * 1000 - (started - exec.scenario.startTime);
  const cut = left > 0 && left < flow.whole_seconds * 1000;
  const stream = openStream(headers, cut ? Math.ceil(left) + "ms" : flow.stream_timeout, heardTo);
  const passed = Date.now() - started;
  // Given up, it has no status, which is no failure of the site's.
  if (cut) stream[3].responseCallback = null;
  const asked = heardTo ? [] : [
    request(talks, headers, "conversations"), request(talks + "/" + NO_TALK, headers, "conversation"),
    request(talks + "/" + NO_TALK + "/messages", headers, "conversation messages"), request(gongzzang.site + flow.member_unread, headers, "unread notifications"),
  ];
  const [heard, ...reads] = http.batch([stream, ...asked]);
  const answered = (reads.length ? reads : [heard]).map(({ timings }) => timings.blocked + timings.connecting + timings.tls_handshaking + timings.sending + timings.waiting);
  caughtUp.add(passed + Math.max(...answered));
  if (cutOff) back.add(started + passed + answered[0] - cutOff);
  const said = heard.body || "";
  typingHeard.add((said.match(/^event: ?typing$/gm) || []).length);
  // Nobody is written to, so nothing was missed.
  if (heardTo && said) readAgain.add(!/^event: ?still$/m.test(said.split("\n\n")[0]));
  for (const [, number] of said.matchAll(/^id: ?(\d+)$/gm)) heardTo = number;
  cutOff = cut ? Date.now() : 0;
  const refused = heard.status === 429;
  if (!cut) streamRefused.add(refused);
  if (!cut && !refused) streamCut.add(heard.status !== 200 || heard.timings.duration < flow.whole_seconds * 1000);
  sleep(/^event: ?over$/m.test(said) ? flow.next_after_seconds : Math.random() * flow.back_within_seconds);
}

const typingLoud = new Counter("typing_loud");
const typingHeard = new Counter("typing_heard");
// One who types says so. A member here stands for the 17 screens open as them, so one in 17 says it to one of them and
// the rest to someone who has none open: as many are told as say it, as when each screen is a person's own.
export function typing_in_a_talk(data) {
  const nth = Math.floor(Math.random() * data.sessions.length);
  const loud = Math.random() < data.sessions.length / 500;
  const headers = Object.assign({ Accept: "application/json", Cookie: data.sessions[nth], Origin: gongzzang.site }, siteHeaders);
  const url = gongzzang.site + signedIn.member_talks + "/" + data.talks[nth][loud ? "loud" : "silent"] + "/typing";
  const said = http.post(url, null, { headers, redirects: 0, tags: { kind: "typing", name: "typing" }, responseType: "none", responseCallback: http.expectedStatuses(204) });
  if (said.headers["X-Dropped"]) typingDropped.add(1);
  else if (loud && said.status === 204) typingLoud.add(1);
}
const typingDropped = new Counter("typing_dropped");

// And meanwhile someone sends what they wrote.
export function saying_in_a_talk(data) {
  const nth = Math.floor(Math.random() * data.sessions.length);
  const headers = Object.assign({ Accept: "application/json", "Content-Type": "application/json", Cookie: data.sessions[nth], Origin: gongzzang.site, "Idempotency-Key": uuid() }, siteHeaders);
  http.post(gongzzang.site + signedIn.member_talks + "/" + data.talks[nth].loud + "/messages", JSON.stringify({ text: "합성 글" }),
    { headers, redirects: 0, tags: { kind: "saying", name: "saying" }, responseType: "none", responseCallback: http.expectedStatuses(200) });
}
const uuid = () => "xxxxxxxx-xxxx-4xxx-8xxx-xxxxxxxxxxxx".replace(/x/g, () => Math.floor(Math.random() * 16).toString(16));

export function beside_the_talk(data) {
  begin();
  const headers = asMember(data);
  step(flow.steps.beside, flow.member_reads.map((path) => request(gongzzang.site + path, headers, path)));
}

export function handleSummary(data) {
  const metrics = {};
  let held = true;
  for (const [name, metric] of Object.entries(data.metrics)) {
    metrics[name] = { type: metric.type, values: metric.values, thresholds: metric.thresholds };
    if (/^(http_req|stream)_/.test(name) && metric.thresholds) {
      for (const verdict of Object.values(metric.thresholds)) held = held && verdict.ok;
    }
  }
  // Each stage's window from the setup's end, which is the scenario's start to within a look.
  const started = (data.setup_data || {}).started_ms;
  const stages = started === undefined ? null : stageEnds.map((end, at) => ({
    stage: String(at),
    from: new Date(started + (at === 0 ? 0 : stageEnds[at - 1]) * 1000).toISOString(),
    to: new Date(started + end * 1000).toISOString(),
  }));
  const summary = { scenario: SCENARIO, slo_held: held, state: data.state, stages, metrics };
  return { [__ENV.SUMMARY_PATH]: JSON.stringify(summary) };
}

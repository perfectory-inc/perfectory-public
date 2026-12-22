// The member flow probe (config/load-test.contract.json flows.member_flow): one walk of what members and staff do, on
// production, as they do it. One synthetic member lists a synthetic parcel, the probe's reviewer publishes it, another
// member reports it, the reviewer takes it down, and each member is told. The listing is a probe's from its first write
// (the listing API marks it by its member), so no list, map, count or queue of anyone else shows it; the walk checks
// that too. The listing carries a photo, which must answer at its public address while the listing is published and
// stop once it is closed, the edge's copies with it. A step that answers otherwise fails the run (k6's exit 110) and names itself in the log.
//
// The check runner (orchestration/foundation_dagster/prod_check.py, check load-test) runs it with GONGZZANG_LOAD (the
// site, its Access token, the probe's members and their password), LOAD_TOKENS and PROBE_REVIEWER (the reviewer's
// private key, its project and the token endpoint). It logs statuses and step names, never a body or a token.
import { sha256 } from "k6/crypto";
import encoding from "k6/encoding";
import exec from "k6/execution";
import http from "k6/http";
import { sleep } from "k6";
import { requiredAnswers, signInMember, siteHeadersOf } from "./sign-in.js";

const load = JSON.parse(open("../../config/load-test.contract.json"));
const platform = JSON.parse(open("../../config/aws-platform.contract.json"));
const connections = JSON.parse(open("../../config/r2-connections.contract.json"));

const SCENARIO = __ENV.SCENARIO;
const scenario = load.scenarios[SCENARIO];
const flow = load.flows[scenario.flow];
const api = "https://" + platform.api_edge.hostname;
const loadTokenHeader = connections.visitor_rate_limit.load_token_header;
const gongzzang = JSON.parse(__ENV.GONGZZANG_LOAD);
const reviewer = JSON.parse(__ENV.PROBE_REVIEWER);
const siteHeaders = siteHeadersOf(gongzzang, loadTokenHeader);
const apiHeaders = { Accept: "application/json" };
const apiToken = JSON.parse(__ENV.LOAD_TOKENS || "{}").api_edge;
if (apiToken) apiHeaders[loadTokenHeader] = apiToken;

const shape = Object.assign({}, scenario, { exec: scenario.flow });
for (const own of ["recurring", "instances", "flow"]) delete shape[own];

export const options = { scenarios: { [SCENARIO]: shape }, userAgent: "perfectory-load-test/" + load.schema_version };

// One request, whose answer must be `expected`: its body as JSON (null when it has none).
function ask(what, method, url, headers, expected, body) {
  const sent = body === undefined ? headers : Object.assign({ "Content-Type": "application/json" }, headers);
  const answer = http.request(method, url, body === undefined ? null : JSON.stringify(body), {
    headers: sent, redirects: 0, tags: { name: what }, responseCallback: http.expectedStatuses(expected),
  });
  if (answer.status !== expected) throw new Error(what + " answered " + answer.status);
  return answer.body ? JSON.parse(answer.body) : null;
}

function base64url(bytes) {
  return encoding.b64encode(bytes, "rawurl");
}

// The reviewer's key as Web Crypto takes it: Zitadel gives an RSA key in PKCS #1 (RFC 8017), and importKey takes
// PKCS #8 (RFC 5958), which is the same key inside one more header.
function pkcs8(pem) {
  const key = new Uint8Array(encoding.b64decode(pem.replace(/-----[^-]+-----/g, "").replace(/\s/g, "")));
  if (pem.indexOf("BEGIN RSA PRIVATE KEY") < 0) return key.buffer;
  const sized = (tag, length) => [tag, 0x82, length >> 8, length & 0xff];
  // INTEGER 0, then SEQUENCE { rsaEncryption, NULL }.
  const algorithm = [0x02, 0x01, 0x00, 0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00];
  const octets = sized(0x04, key.length);
  const header = sized(0x30, algorithm.length + octets.length + key.length).concat(algorithm, octets);
  const wrapped = new Uint8Array(header.length + key.length);
  wrapped.set(header);
  wrapped.set(key, header.length);
  return wrapped.buffer;
}

// The reviewer's token: its key's signed assertion for one (RFC 7523), with its roles of the platform's project.
async function reviewerToken() {
  const now = Math.floor(Date.now() / 1000);
  const issuer = reviewer.token_url.split("/").slice(0, 3).join("/");
  const claims = { iss: reviewer.key.userId, sub: reviewer.key.userId, aud: issuer, iat: now, exp: now + flow.assertion_seconds };
  const signed = base64url(JSON.stringify({ alg: "RS256", kid: reviewer.key.keyId })) + "." + base64url(JSON.stringify(claims));
  const algorithm = { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" };
  const key = await crypto.subtle.importKey("pkcs8", pkcs8(reviewer.key.key), algorithm, false, ["sign"]);
  const signature = await crypto.subtle.sign(algorithm, key, new Uint8Array([...signed].map((letter) => letter.charCodeAt(0))));
  const answer = http.post(reviewer.token_url, {
    grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
    scope: flow.reviewer_scope.replace("{project_id}", reviewer.project_id),
    assertion: signed + "." + base64url(signature),
  }, { tags: { name: "the reviewer's token" } });
  if (answer.status !== 200) throw new Error("the reviewer's token answered " + answer.status);
  return JSON.parse(answer.body).access_token;
}

function ifMatch(version, headers) {
  return Object.assign({ "If-Match": '"' + version + '"' }, headers);
}

// What a run that stopped part way left: the reports and listings waiting for the reviewer, and the lister's published
// one. Only what is older than leftover_minutes, so a walk running beside this one keeps its own.
function clearLeftovers(asLister, asReviewer) {
  const old = (stamp) => Date.parse(stamp) < Date.now() - flow.leftover_minutes * 60 * 1000;
  for (const report of ask("the reports' queue", "GET", api + "/v1/review/reports", asReviewer, 200).reports) {
    if (old(report.reported_at)) ask("an old report's dismissal", "POST", api + "/v1/review/reports/" + report.report_id + ":decide", asReviewer, 200, { decision: "dismiss" });
  }
  const act = (listing, action) => ask("an old listing's " + action, "POST", api + "/v1/listings/" + listing.listing_id + ":" + action, ifMatch(listing.version, asReviewer), 200, { reason: flow.note });
  for (const listing of ask("the review queue", "GET", api + "/v1/review/listings", asReviewer, 200).listings) {
    if (old(listing.updated_at)) act(listing, "reject");
  }
  for (const { listing } of ask("the lister's listings", "GET", gongzzang.site + "/api/proxy/listings/mine", asLister, 200).listings) {
    if (listing.status === "published" && old(listing.updated_at)) act(listing, "close");
  }
}

// `who` is told `kind` of the listing within notice_seconds: the news goes through the outbox relay and the inbox.
function told(who, headers, kind, listingId) {
  const until = Date.now() + flow.notice_seconds * 1000;
  for (;;) {
    const page = ask(who + "'s notifications", "GET", gongzzang.site + "/api/proxy/me/notifications", headers, 200);
    if (page.notifications.some((each) => each.kind === kind && each.payload.listing_id === listingId)) return;
    if (Date.now() > until) throw new Error(who + " was not told " + kind + " in " + flow.notice_seconds + " s");
    sleep(flow.notice_every_seconds);
  }
}

// A new photo's key: a one-pixel PNG with this walk's own bytes after its end, so that no other walk names the same
// key, put as the listing form puts one. The PUT goes to the photo store with its signed headers alone.
function uploadPhoto(site, headers) {
  const pixel = new Uint8Array(encoding.b64decode(flow.photo_png));
  const bytes = new Uint8Array(pixel.length + 16);
  bytes.set(pixel);
  bytes.set(crypto.getRandomValues(new Uint8Array(16)), pixel.length);
  const upload = ask("the photo's upload", "POST", site + "/photos", headers, 201, { sha256: sha256(bytes.buffer, "hex"), media_type: "image/png" });
  const put = http.put(upload.url, bytes.buffer, { headers: upload.headers, tags: { name: "the photo's PUT" } });
  if (put.status !== 200) throw new Error("the photo's PUT answered " + put.status);
  return ask("the photo's confirm", "POST", site + "/photos/" + upload.upload_id, headers, 200).key;
}

// Where a visitor reads the photo `key`: as stored, and the smallest size a screen shows.
function photoAddresses(key) {
  const { widths, fit, formats } = connections.parcel_media.display;
  const format = formats[formats.length - 1].format;
  return [api + "/" + key, api + "/cdn-cgi/image/width=" + widths[0] + ",fit=" + fit + ",format=" + format + "/" + key];
}

// The photo answers nowhere within photo_gone_seconds of the close: a queue purges the edge's copies.
function gone(addresses) {
  const until = Date.now() + flow.photo_gone_seconds * 1000;
  for (const url of addresses) {
    while (http.get(url, { headers: apiHeaders, tags: { name: "the closed listing's photo" }, responseCallback: http.expectedStatuses(200, 404) }).status !== 404) {
      if (Date.now() > until) throw new Error("the closed listing's photo still answers after " + flow.photo_gone_seconds + " s");
      sleep(flow.notice_every_seconds);
    }
  }
}

async function walk() {
  const answers = requiredAnswers(ask("the current terms", "GET", api + "/v1/consents/terms", apiHeaders, 200), flow.required_terms);
  const [asLister, asReporter] = gongzzang.members.map((member) =>
    Object.assign({ Accept: "application/json", Cookie: signInMember(gongzzang, siteHeaders, member, answers, flow.member_list) }, siteHeaders));
  const asReviewer = Object.assign({ Authorization: "Bearer " + (await reviewerToken()) }, apiHeaders);
  clearLeftovers(asLister, asReviewer);

  const site = gongzzang.site + "/api/proxy/listings";
  const [business] = ask("the lister's businesses", "GET", gongzzang.site + "/api/proxy/me/businesses", asLister, 200).businesses;
  if (business === undefined) throw new Error("the lister represents no business");
  const key = uploadPhoto(site, asLister);
  const draft = ask("the new listing", "POST", site + "?business_id=" + business.business_id, asLister, 201, Object.assign({ photos: [key] }, flow.listing));
  const id = draft.listing_id;
  const submitted = ask("the submit", "POST", site + "/" + id + ":submit", ifMatch(draft.version, asLister), 200);
  if (!ask("the review queue", "GET", api + "/v1/review/listings", asReviewer, 200).listings.some((each) => each.listing_id === id)) {
    throw new Error("the reviewer's queue lacks the listing");
  }
  ask("the publish", "POST", api + "/v1/listings/" + id + ":publish", ifMatch(submitted.version, asReviewer), 200);

  // The photo is read twice, so that the edge holds a copy for the close to purge.
  const addresses = photoAddresses(key);
  for (const url of addresses.concat(addresses)) {
    const photo = http.get(url, { headers: apiHeaders, tags: { name: "the published listing's photo" } });
    if (photo.status !== 200) throw new Error("the published listing's photo answered " + photo.status);
  }

  // Shown to no one: not to a visitor or a member who asks for it, nor on the newest page of either's list.
  ask("a visitor's read of it", "GET", api + "/v1/listings/" + id, apiHeaders, 404);
  ask("a member's read of it", "GET", site + "/" + id, asReporter, 404);
  for (const [who, url, headers] of [["a visitor", api + "/v1/listings", apiHeaders], ["a member", site, asReporter]]) {
    if (ask(who + "'s list", "GET", url, headers, 200).listings.some((each) => each.listing_id === id)) {
      throw new Error(who + "'s list shows the probe's listing");
    }
  }

  const report = ask("the report", "POST", site + "/" + id + "/reports", asReporter, 201, { reason: flow.report_reason });
  const decided = ask("the decision", "POST", api + "/v1/review/reports/" + report.report_id + ":decide", asReviewer, 200, { decision: flow.decision, note: flow.note });
  if (decided.listing.status !== "closed") throw new Error("the decision left the listing " + decided.listing.status);
  gone(addresses);
  told("the reporter", asReporter, "listing_report_decided", id);
  told("the lister", asLister, "listing_taken_down", id);
}

export async function member_flow() {
  try {
    await walk();
  } catch (error) {
    exec.test.fail(error.message);
  }
}

export function handleSummary(data) {
  const metrics = {};
  for (const [name, metric] of Object.entries(data.metrics)) metrics[name] = { type: metric.type, values: metric.values, thresholds: metric.thresholds };
  return { [__ENV.SUMMARY_PATH]: JSON.stringify({ scenario: SCENARIO, slo_held: null, state: data.state, stages: null, metrics }) };
}

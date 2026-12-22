// A synthetic member's sign-in as a member signs in, shared by services.js (the signed-in Gongzzang flow) and
// member-flow.js (the member flow probe): the site's own login form, the consents and the first list.
import http from "k6/http";

// Every site request's headers: the site's Access service token (Cloudflare Access's service token headers) and its
// load token.
export function siteHeadersOf(gongzzang, loadTokenHeader) {
  const headers = { "CF-Access-Client-Id": gongzzang.access.client_id, "CF-Access-Client-Secret": gongzzang.access.client_secret };
  const token = JSON.parse(__ENV.LOAD_TOKENS || "{}").gongzzang_app;
  if (token) headers[loadTokenHeader] = token;
  return headers;
}

// A member's answers to the current terms at the first sign-in: the required kinds given, the rest refused.
export function requiredAnswers(terms, required) {
  return terms.map((each) => ({ terms_id: each.terms_id, given: required.indexOf(each.kind) >= 0 }));
}

// One request of the sign-in, its body read: a redirect is an answer here.
function signInStep(method, url, body, headers, jar, what) {
  const answer = http.request(method, url, body, {
    headers, jar, redirects: 0, responseType: "text", tags: { kind: "setup", name: what },
    responseCallback: http.expectedStatuses(200, 201, 204, 302, 303, 307),
  });
  if (answer.status >= 400 || answer.status === 0) throw new Error(what + " answered " + answer.status);
  return answer;
}

// `member` signed in through the site's own login form, their answers to the current terms, and the list as that member
// (it must hold a listing): the site's Cookie header of the session it set.
export function signInMember(gongzzang, siteHeaders, member, answers, memberList) {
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
  const answered = Object.assign({ "Content-Type": "application/json" }, siteHeaders);
  signInStep("POST", gongzzang.site + "/api/proxy/me/consents", JSON.stringify({ answers }), answered, jar, "setup consents");
  const list = signInStep("GET", gongzzang.site + memberList, null, Object.assign({ Accept: "application/json" }, siteHeaders), jar, "setup member list");
  if (!(JSON.parse(list.body).listings.length > 0)) throw new Error("a signed-in member's list holds no listing");
  return cookies;
}

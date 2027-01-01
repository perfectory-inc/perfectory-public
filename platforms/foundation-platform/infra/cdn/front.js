// What a front does before a request goes on (main.tf associates it with the front's paths, CloudFront Functions runtime 2.0,
// which has neither for-of, nor ?., nor await inside a function within a function):
//
// - Answers itself what a person has closed (contract closing): why, and when it opens again. What is closed is a key of
//   the store, written by the words `close` and `open` alone; no deployment writes or reads one, so what was closed
//   before a deployment is closed after it.
// - Hands a service the named headers alone. An origin request policy holds ten and ours are more; a policy that
//   forwards every header goes with this function, and nothing it does not name passes.
import cf from 'cloudfront';

// Written by main.tf in its place:
//   closable {name: [[methods or null for all, pattern], ...]}  what a request belongs to, of which any may be closed
//   relay    the beginning under which a web passes a service's own paths on, or ''
//   origins  the sites whose browsers may read an answer
//   headers  what goes on to a service, or [] for an origin that chooses for itself
const FRONT = { closable: {}, relay: '', origins: [], headers: [] };

// A function that changes one of these answers 502 (Developer Guide, restrictions on all edge functions).
const READ_ONLY = ['cdn-loop', 'content-length', 'host', 'transfer-encoding', 'via'];

async function closed(names) {
  for (let i = 0; i < names.length; i += 1) {
    try {
      if (await cf.kvs().exists(names[i])) return await cf.kvs().get(names[i], { format: 'json' });
    } catch (error) {
      // Nobody is turned away because the store did not answer.
      console.log(`closed? ${names[i]}: ${error}`);
    }
  }
  return null;
}

/** `time` as a clock in Korea shows it: 1월 5일 15:30. */
function inKorea(time) {
  const there = new Date(time + 9 * 3600 * 1000);
  const minute = there.getUTCMinutes();
  return `${there.getUTCMonth() + 1}월 ${there.getUTCDate()}일 ${there.getUTCHours()}:${minute < 10 ? '0' : ''}${minute}`;
}

function notice(request, said) {
  const until = Date.parse(said.until);
  const again = Math.ceil((until - Date.now()) / 1000);
  const text = again > 0 ? `${said.why} 다시 여는 때: ${inKorea(until)}` : said.why;
  const accept = request.headers.accept;
  const page = request.method === 'GET' && accept !== undefined && accept.value.indexOf('text/html') !== -1;
  const headers = {
    'content-type': { value: page ? 'text/html; charset=utf-8' : 'application/problem+json' },
    'cache-control': { value: 'no-store' },
  };
  if (again > 0) headers['retry-after'] = { value: String(again) };
  const origin = request.headers.origin;
  if (origin !== undefined && FRONT.origins.indexOf(origin.value) !== -1) {
    headers['access-control-allow-origin'] = { value: origin.value };
    headers.vary = { value: 'Origin' };
  }
  const shown = text.replace(/&/g, '&amp;').replace(/</g, '&lt;');
  return {
    statusCode: 503,
    statusDescription: 'Service Unavailable',
    headers: headers,
    body: {
      encoding: 'text',
      data: page
        ? `<!doctype html><html lang="ko"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>잠시 닫았습니다</title><body style="font:17px/1.6 sans-serif;max-width:32em;margin:20vh auto;padding:0 24px"><h1 style="font-size:24px">잠시 닫았습니다</h1><p>${shown}</p></body></html>`
        : JSON.stringify({ status: 503, code: 'closed', title: text, detail: text }),
    },
  };
}

async function handler(event) {
  const request = event.request;
  // A browser asks with OPTIONS whether it may ask: the answer to what it then asks says it.
  if (request.method !== 'OPTIONS') {
    const own = FRONT.relay !== '' && request.uri.indexOf(`${FRONT.relay}/`) === 0 ? request.uri.slice(FRONT.relay.length) : request.uri;
    const said = await closed(Object.keys(FRONT.closable).filter((name) => FRONT.closable[name].some((rule) =>
      (rule[0] === null || rule[0].indexOf(request.method) !== -1) && new RegExp(rule[1]).test(own))));
    if (said !== null) return notice(request, said);
  }
  if (FRONT.headers.length > 0) {
    Object.keys(request.headers).forEach((name) => {
      if (FRONT.headers.concat(READ_ONLY).indexOf(name) === -1) delete request.headers[name];
    });
  }
  return request;
}

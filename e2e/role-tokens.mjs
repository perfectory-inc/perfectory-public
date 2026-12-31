// What AWS signs for the roles of our services: its keys, and one token for each that says it calls the member API, as
// files the stack's edge answers with (Caddyfile). Each service's access key is its name, by which its token is found.
//   node role-tokens.mjs <directory> <issuer>    prints the member API's CALLERS setting
import { generateKeyPairSync, sign } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";

const [, , directory, issuer] = process.argv;
const root = new URL("../", import.meta.url);
const services = {
  "gongzzang-web": "products/gongzzang/apps/web",
  "listing-api": "platforms/foundation-platform/services/foundation-listing-api",
};
const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "P-384" });
const written = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
const until = Math.floor(Date.now() / 1000) + 6 * 3600;
const callers = {};
for (const [name, path] of Object.entries(services)) {
  const { calls } = JSON.parse(readFileSync(new URL(`${path}/service.json`, root), "utf8"));
  if (!calls.includes("member-api")) continue;
  callers[name] = `arn:aws:iam::000000000000:role/${name}`;
  const said = `${written({ alg: "ES384", kid: "e2e", typ: "JWT" })}.${written({ iss: issuer, sub: callers[name], aud: "member-api", jti: name, iat: until - 6 * 3600, exp: until })}`;
  const token = `${said}.${sign("sha384", Buffer.from(said), { key: privateKey, dsaEncoding: "ieee-p1363" }).toString("base64url")}`;
  writeFileSync(
    `${directory}/${name}.xml`,
    `<GetWebIdentityTokenResponse xmlns="https://sts.amazonaws.com/doc/2011-06-15/"><GetWebIdentityTokenResult><WebIdentityToken>${token}</WebIdentityToken><Expiration>${new Date(until * 1000).toISOString()}</Expiration></GetWebIdentityTokenResult></GetWebIdentityTokenResponse>`,
  );
}
mkdirSync(`${directory}/.well-known`);
writeFileSync(`${directory}/.well-known/openid-configuration`, JSON.stringify({ issuer, jwks_uri: `${issuer}/keys` }));
writeFileSync(`${directory}/keys`, JSON.stringify({ keys: [{ ...publicKey.export({ format: "jwk" }), kid: "e2e", alg: "ES384", use: "sig" }] }));
console.log(JSON.stringify(callers));

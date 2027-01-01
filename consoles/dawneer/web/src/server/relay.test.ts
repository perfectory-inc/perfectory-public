import { afterEach, describe, expect, it, vi } from "vitest";
import { askedFor } from "./relay";

const ID = "00000000-0000-5000-8000-000000000001";
const asked = (method: string, path: string) => askedFor(method, `/api/platform${path}`)?.address;
const passes = (route: string) => {
  const [method = "", path = ""] = route.split(" ");
  return asked(method, path) !== undefined;
};

afterEach(() => vi.unstubAllEnvs());

describe("what a signed-in browser may ask for", () => {
  it("is asked of the service that holds it", () => {
    expect(asked("GET", "/catalog/v1/pipeline-graph")).toBe("http://foundation.example.test/catalog/v1/pipeline-graph");
    expect(asked("GET", "/v1/industrial-complexes/index/current.json")).toBe("https://api.example.test/v1/industrial-complexes/index/current.json");
    expect(asked("GET", "/data-catalog/v1/lanes")).toBe("http://foundation.example.test/data-catalog/v1/lanes");
    expect(asked("GET", "/identity/v1/staff-names")).toBe("http://foundation.example.test/identity/v1/staff-names");
    expect(asked("GET", "/v1/staff/reports")).toBe("https://api.example.test/v1/staff/reports");
    expect(asked("GET", `/v1/staff/claims/${ID}`)).toBe(`https://api.example.test/v1/staff/claims/${ID}`);
  });

  it("names a place by its own kind of id", () => {
    for (const route of [
      "POST /data-catalog/v1/lanes/admin_boundary_release/run-now",
      "PUT /identity/v1/staff-accounts/123/roles",
      // The number we give a new account is longer than the login server's own.
      "PUT /identity/v1/staff-accounts/8123456789012345678901234567/name",
      "GET /v1/staff/inquiries/abc123",
      `POST /v1/staff/members/${ID}/memberships/${ID}/end`,
      `DELETE /v1/staff/conversations/${ID}/messages/12`,
      `POST /v1/staff/conversations/${ID}/visits/3/cancel`,
      `POST /v1/staff/conversations/${ID}/photos`,
      "POST /v1/staff/deal-assignees/123/release",
    ])
      expect(passes(route), route).toBe(true);
  });

  it.each([
    // Another method.
    "DELETE /catalog/v1/lineage-review/items",
    "POST /catalog/v1/lineage-review/items",
    "POST /catalog/v1/pipeline-graph",
    "POST /v1/industrial-complexes/index/current.json",
    "POST /data-catalog/v1/lanes",
    "GET /data-catalog/v1/lanes/admin_boundary_release/run-now",
    // The chain is written by the actions it records.
    "POST /data-catalog/v1/audit/events",
    "DELETE /data-catalog/v1/audit/events",
    "POST /v1/terms/versions",
    `GET /v1/staff/members/${ID}/suspension`,
    // A contact is opened, never fetched ahead.
    `GET /v1/staff/deal-requests/${ID}/contact`,
    // An account is turned off, never deleted.
    "DELETE /identity/v1/staff-accounts/123",
    // The console's own server asks for these itself.
    "POST /v1/staff/sessions",
    "GET /identity/v1/staff/password",
    // Another route.
    "GET /v1/industrial-complexes/index/currentxjson",
    `POST /catalog/v1/lineage-review/items/${ID}/delete`,
    "GET /data-catalog/v1/graphql",
    "GET /data-catalog/v1/audit",
    "GET /data-catalog/v1/audit/events/1",
    `POST /v1/listings/${ID}/submit`,
    `PUT /v1/listings/${ID}`,
    "GET /v1/me",
    `POST /v1/staff/conversations/${ID}/close`,
    `PUT /v1/staff/conversations/${ID}/messages`,
    // One message is taken back, never the conversation.
    `DELETE /v1/staff/conversations/${ID}`,
    `DELETE /v1/staff/conversations/${ID}/messages`,
    "POST /identity/v1/staff-accounts/123/password",
    "POST /identity/v1/staff/sessions/revoke",
    // Not an id, or something beside it.
    "GET /catalog/v1/lineage-review/items/../../internal",
    "GET /catalog/v1/lineage-review/items/%2e%2e/%2e%2e/internal",
    "GET /catalog/v1///other.example.test/pipeline-graph",
    `GET /catalog/v1/lineage-review/items/${ID}/`,
    `GET /v1/x/industrial-complexes/profile/${ID}.json`,
    `GET /catalog/v1/lineage-review/items/${ID}%0A`,
    "POST /data-catalog/v1/lanes/../run-now",
    "POST /data-catalog/v1/lanes//run-now",
    "POST /identity/v1/staff-accounts//deactivate",
    `POST /identity/v1/staff-accounts/${"1".repeat(129)}/deactivate`,
    "GET /v1/staff/inquiries/a%2Fb",
    "GET /v1/staff/inquiries/a.b",
    "GET /v1/staff/documents/not-an-id",
    `DELETE /v1/staff/conversations/${ID}/messages/`,
    `DELETE /v1/staff/conversations/${ID}/messages/x`,
    "POST /v1/staff/deal-assignees/../release",
  ])("is not %s", (route) => {
    expect(passes(route)).toBe(false);
  });
});

it("says which settings are missing, never what one holds", async () => {
  vi.resetModules();
  vi.stubEnv("OIDC_CLIENT_ID", "");
  vi.stubEnv("DAWNEER_DATABASE_URL", "mysql://someone:made-up@db.example.test/x");
  const { settings } = await import("./settings");
  expect(settings).toThrow(/OIDC_CLIENT_ID[\s\S]*DAWNEER_DATABASE_URL|DAWNEER_DATABASE_URL[\s\S]*OIDC_CLIENT_ID/);
  expect(settings).not.toThrow(/made-up/);
});

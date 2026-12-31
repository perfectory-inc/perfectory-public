import { afterEach, describe, expect, it, vi } from "vitest";
import { addressOf } from "./relay";

const ID = "00000000-0000-5000-8000-000000000001";
const passes = (route: string) => {
  const [method = "", api = "", path = ""] = route.split(" ");
  return addressOf(method, api, path) !== null;
};

afterEach(() => vi.unstubAllEnvs());

describe("what a signed-in browser may ask for", () => {
  it("is asked of the service that holds it", () => {
    expect(addressOf("GET", "foundation", "pipeline-graph")).toBe("http://foundation.example.test/catalog/v1/pipeline-graph");
    expect(addressOf("GET", "documents", "industrial-complexes/index/current.json")).toBe("https://api.example.test/v1/industrial-complexes/index/current.json");
    expect(addressOf("GET", "data-catalog", "lanes")).toBe("http://foundation.example.test/data-catalog/v1/lanes");
    expect(addressOf("GET", "identity", "staff-names")).toBe("http://identity.example.test/identity/v1/staff-names");
    expect(addressOf("GET", "listing", "staff/reports")).toBe("https://api.example.test/v1/staff/reports");
    expect(addressOf("GET", "member", `staff/claims/${ID}`)).toBe(`https://api.example.test/v1/staff/claims/${ID}`);
  });

  it("names a place by its own kind of id", () => {
    for (const route of [
      "POST data-catalog lanes/admin_boundary_release/run-now",
      "PUT identity staff-accounts/123/roles",
      // The number the identity API gives a new account is longer than the login server's own.
      "PUT identity staff-accounts/8123456789012345678901234567/name",
      "GET member staff/inquiries/abc123",
      `POST member staff/members/${ID}/memberships/${ID}/end`,
      `DELETE member staff/conversations/${ID}/messages/12`,
      `POST member staff/conversations/${ID}/visits/3/cancel`,
      `POST member staff/conversations/${ID}/photos`,
      "POST member staff/deal-assignees/123/release",
    ])
      expect(passes(route), route).toBe(true);
  });

  it.each([
    // Another method.
    "DELETE foundation lineage-review/items",
    "POST foundation lineage-review/items",
    "POST foundation pipeline-graph",
    "POST documents industrial-complexes/index/current.json",
    "POST data-catalog lanes",
    "GET data-catalog lanes/admin_boundary_release/run-now",
    // The chain is written by the actions it records.
    "POST data-catalog audit/events",
    "DELETE data-catalog audit/events",
    "POST member terms/versions",
    "GET member terms/versions/../../staff/terms",
    `GET member staff/members/${ID}/suspension`,
    // A contact is opened, never fetched ahead.
    `GET member staff/deal-requests/${ID}/contact`,
    // An account is turned off, never deleted.
    "DELETE identity staff-accounts/123",
    // Another route.
    "GET documents industrial-complexes/index/currentxjson",
    `POST foundation lineage-review/items/${ID}/delete`,
    "GET data-catalog graphql",
    "GET data-catalog audit",
    "GET data-catalog audit/events/1",
    `GET listing places/${ID}`,
    `POST listing listings/${ID}/submit`,
    `PUT listing listings/${ID}`,
    "GET member me",
    `POST member staff/conversations/${ID}/close`,
    `PUT member staff/conversations/${ID}/messages`,
    // One message is taken back, never the conversation.
    `DELETE member staff/conversations/${ID}`,
    `DELETE member staff/conversations/${ID}/messages`,
    "POST identity staff-accounts/123/password",
    "POST identity staff/sessions/revoke",
    // Another service's.
    "GET foundation staff/listings",
    "GET foundation entity",
    "GET nowhere pipeline-graph",
    // Not an id, or something beside it.
    "GET foundation lineage-review/items/../../internal",
    "GET foundation lineage-review/items/%2e%2e/%2e%2e/internal",
    "GET foundation //other.example.test/pipeline-graph",
    `GET foundation lineage-review/items/${ID}/`,
    `GET documents x/industrial-complexes/profile/${ID}.json`,
    `GET foundation lineage-review/items/${ID}%0A`,
    `GET foundation lineage-review/items/${ID}\n`,
    "POST data-catalog lanes/Admin/run-now",
    "POST data-catalog lanes/../run-now",
    "POST data-catalog lanes//run-now",
    "POST data-catalog lanes/1lane/run-now",
    "POST identity staff-accounts/a1/deactivate",
    "POST identity staff-accounts//deactivate",
    `POST identity staff-accounts/${"1".repeat(41)}/deactivate`,
    "GET member staff/inquiries/a%2Fb",
    "GET member staff/inquiries/a.b",
    "GET member staff/documents/not-an-id",
    `DELETE member staff/conversations/${ID}/messages/`,
    `DELETE member staff/conversations/${ID}/messages/x`,
    "POST member staff/deal-assignees/../release",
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

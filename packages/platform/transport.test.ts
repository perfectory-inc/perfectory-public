import { afterEach, expect, it, vi } from "vitest";
import { invitedTo, myDocument, uploadDocument } from "./generated/member";
import { myStandingOptions } from "./generated/member/@tanstack/react-query.gen";
import { RELAYED } from "./generated/relay";
import { clientFor, PlatformError } from "./index";

const answering = (answer: () => Response) => {
  const sent = vi.fn<typeof fetch>(async () => answer());
  return { sent, client: clientFor("http://member.invalid", sent) };
};

afterEach(() => vi.unstubAllGlobals());

it("sends a call to the server it is for and reads its answer", async () => {
  const { sent, client } = answering(() => Response.json({ organization_name: "한울" }));
  const { data } = await invitedTo({ client, path: { code: "a/b 한글?" } });
  expect(data).toEqual({ organization_name: "한울" });
  expect(sent.mock.calls[0]?.[0]).toBe(
    "http://member.invalid/v1/invites/a%2Fb%20%ED%95%9C%EA%B8%80%3F",
  );
});

it("throws a refusal with the service's code", async () => {
  const { client } = answering(() =>
    Response.json({ status: 404, code: "no-such-invite" }, { status: 404 }),
  );
  const refused = await invitedTo({ client, path: { code: "x" } }).catch((e: unknown) => e);
  expect(refused).toBeInstanceOf(PlatformError);
  expect(refused).toMatchObject({ status: 404, code: "no-such-invite" });
});

it("throws a refusal that is not JSON by its status alone", async () => {
  const { client } = answering(() => new Response("<html>", { status: 502 }));
  await expect(invitedTo({ client, path: { code: "x" } })).rejects.toMatchObject({
    status: 502,
    code: undefined,
  });
});

it("sends a file as the type it is", async () => {
  const { sent, client } = answering(() => Response.json({}));
  const body = new Blob(["x"], { type: "image/png" });
  await uploadDocument({ client, body, query: { kind: "business_certificate" } });
  expect(new Headers(sent.mock.calls[0]?.[1]?.headers).get("content-type")).toBe("image/png");
});

it.each(["..", "."])("refuses the path value %s before it is sent", async (document_id) => {
  const { sent, client } = answering(() => Response.json({}));
  await expect(myDocument({ client, path: { document_id } })).rejects.toThrow(TypeError);
  expect(sent).not.toHaveBeenCalled();
});

it("goes through the web's relay in a browser and refuses a nameless client on a server", async () => {
  await expect(invitedTo({ path: { code: "x" } })).rejects.toThrow("names its client");
  const sent = vi.fn<typeof fetch>(async () => Response.json({}));
  vi.stubGlobal("window", {});
  vi.stubGlobal("fetch", sent);
  await invitedTo({ path: { code: "x" } });
  expect(sent.mock.calls[0]?.[0]).toBe("/api/platform/v1/invites/x");
});

it("gives a read the same key whichever client reads it", () => {
  const { client } = answering(() => Response.json({}));
  expect(myStandingOptions({ client }).queryKey).toEqual(myStandingOptions().queryKey);
});

it("relays what a member or anyone may ask and nothing of the staff's or the services'", () => {
  const relayed = RELAYED.map(({ operationId }) => operationId);
  expect(relayed).toEqual(expect.arrayContaining(["myStanding", "takeInterest", "consentTerms"]));
  expect(RELAYED.filter(({ path }) => /staff|sign-in|sign-out/.test(path))).toEqual([]);
});

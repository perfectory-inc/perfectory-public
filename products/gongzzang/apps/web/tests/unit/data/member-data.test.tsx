import { PlatformError } from "@perfectory/platform";
import {
  interestsQueryKey,
  myClaimsOptions,
  myMembershipsOptions,
  notificationsOptions,
} from "@perfectory/platform/member/query";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { businessChanged, paperOptions, uploadPaper } from "@/lib/data/business";
import { useInterest } from "@/lib/data/interests";
import {
  answerTerms,
  comeBack,
  myTermsOptions,
  readMembership,
  recordIdentity,
  signUp,
  verifyMe,
  withConsent,
} from "@/lib/data/membership";
import { notificationsRead, unreadOptions } from "@/lib/data/notifications";
import { verifyIdentity } from "@/lib/members/identity";

vi.mock("@/lib/members/identity", () => ({ verifyIdentity: vi.fn() }));
vi.mock("@/lib/session/signed-in", () => ({ useSignedIn: () => true }));

const relay = vi.fn<(call: string, body: unknown) => Response | undefined>();
const calls = () => relay.mock.calls.map(([call]) => call);
const refusal = (status: number, code: string) => Response.json({ status, code }, { status });

beforeEach(() => {
  relay.mockReset();
  vi.stubGlobal("fetch", async (address: string, init: RequestInit = {}) => {
    const call = `${init.method ?? "GET"} ${address.replace("/api/platform/v1", "")}`;
    const { body } = init;
    return (
      relay(call, typeof body === "string" ? JSON.parse(body) : body) ??
      new Response(null, { status: 204 })
    );
  });
});

const version = (terms_id: string, kind: string) => ({ terms_id, kind, title: terms_id });
const terms = (...required: unknown[]) => ({ published: true, required, offered: [] });

describe("membership", () => {
  it.each([
    ["none", "/terms/actions/membership"],
    ["left", "/terms/actions/membership"],
    ["member", "/me/consents/actions/membership"],
    ["suspended", "/me/consents/actions/membership"],
  ])("reads what one who is %s has to answer", async (state, asked) => {
    relay.mockImplementation((call) =>
      Response.json(call.endsWith("/me/standing") ? { state } : terms(version("t", "marketing"))),
    );
    const membership = await readMembership();
    expect(membership).toMatchObject({ state, terms: { required: [{ terms_id: "t" }] } });
    expect(calls()).toEqual(["GET /me/standing", `GET ${asked}`]);
  });

  it("joins as a person with what was agreed to", async () => {
    relay.mockReturnValue(Response.json({}, { status: 201 }));
    expect(await signUp(["tos"], "h.1")).toBe("joined");
    expect(relay).toHaveBeenCalledWith("POST /me", {
      kind: "person",
      consents: ["tos"],
      identity_token: "h.1",
    });
  });

  it.each([signUp.bind(null, []), recordIdentity, comeBack])(
    "tells a sign-in now another member's from one that joined, and throws the rest",
    async (join) => {
      relay.mockReturnValueOnce(refusal(409, "linked"));
      expect(await join("h.1")).toBe("linked");
      relay.mockReturnValueOnce(refusal(409, "already_member"));
      expect(await join("h.1")).toBe("joined");
      relay.mockReturnValueOnce(refusal(422, "identity_refused"));
      await expect(join("h.1")).rejects.toMatchObject({ code: "identity_refused" });
    },
  );

  it("starts the verification of whoever is signed in", async () => {
    relay.mockReturnValue(Response.json({ auth_url: "https://window.test/", handle: "h" }));
    vi.mocked(verifyIdentity).mockImplementation(async (start) => {
      expect(await start?.("https://app.test/back")).toMatchObject({ handle: "h" });
      return "h.1";
    });
    expect(await verifyMe()).toBe("h.1");
    const sent = { return_url: "https://app.test/back" };
    expect(relay).toHaveBeenCalledWith("POST /me/identity-verifications", sent);
  });

  it("shows each kind's latest answer, and which only leaving ends", async () => {
    const answers = [
      { kind: "marketing", given: true, at: "2026-12-01T00:00:00Z" },
      { kind: "marketing", given: false, at: "2026-12-02T00:00:00Z" },
      { kind: "terms_of_service", given: true, at: "2026-12-01T00:00:00Z" },
    ];
    const tos = version("tos", "terms_of_service");
    const versions = [tos, version("mk", "marketing"), version("third", "third_party")];
    relay.mockImplementation((call) => {
      if (call === "GET /terms") return Response.json(versions);
      return Response.json(call === "GET /me/consents" ? answers : terms(tos));
    });
    const mine = await new QueryClient().fetchQuery(myTermsOptions());
    expect(mine.map((each) => [each.version.terms_id, each.given, each.leaveOnly])).toEqual([
      ["tos", true, true],
      ["mk", false, false],
      ["third", false, false],
    ]);
  });

  it("answers version by version and stops at a refusal", async () => {
    relay.mockReturnValueOnce(refusal(422, "consent_not_current"));
    const both = [
      { terms_id: "a", given: true },
      { terms_id: "b", given: false },
    ];
    await expect(answerTerms(both)).rejects.toMatchObject({ code: "consent_not_current" });
    expect(relay.mock.calls).toEqual([["POST /me/consents", both[0]]]);
  });
});

describe("a request that waits for a consent", () => {
  const required = () => new PlatformError(403, "consent_required", {});

  it("asks the action's versions and is sent once more", async () => {
    relay.mockImplementation(() => Response.json(terms(version("t", "third_party"))));
    const request = vi.fn().mockRejectedValueOnce(required()).mockResolvedValueOnce("done");
    const ask = vi.fn(async () => true);
    expect(await withConsent("listing_inquiry", request, ask)).toBe("done");
    expect(calls()).toEqual(["GET /me/consents/actions/listing_inquiry"]);
    expect(ask).toHaveBeenCalledWith(terms(version("t", "third_party")));
  });

  it("stays refused when the member does not agree, and asks nothing for another refusal", async () => {
    relay.mockImplementation(() => Response.json(terms()));
    const no = async () => false;
    const refused = withConsent("x", () => Promise.reject(required()), no);
    await expect(refused).rejects.toMatchObject({ code: "consent_required" });
    const other = new PlatformError(403, "not_verified", {});
    await expect(withConsent("x", () => Promise.reject(other), no)).rejects.toBe(other);
    expect(relay).toHaveBeenCalledTimes(1);
  });
});

describe("a paper", () => {
  it("goes as the file it is, with the member's word where it is asked for", async () => {
    relay.mockImplementation(() => Response.json({ document_id: "d" }));
    const file = new File(["%PDF"], "a.pdf", { type: "application/pdf" });
    expect(await uploadPaper("other", file)).toEqual({ document_id: "d" });
    await uploadPaper("power_of_attorney", file, { listingId: "l", stated: true });
    expect(calls()).toEqual([
      "POST /me/documents?kind=other",
      "POST /me/documents?kind=power_of_attorney&listing_id=l&statement=2026-12-24",
    ]);
    expect(relay.mock.calls[0]?.[1]).toBe(file);
  });

  it("is asked for again until it is read", () => {
    const { refetchInterval } = paperOptions("d");
    const between = (state: string) => refetchInterval({ state: { data: { state } as never } });
    expect([between("waiting"), between("reading"), between("read")]).toEqual([
      1_500,
      1_500,
      false,
    ]);
    expect(refetchInterval({ state: { data: undefined } })).toBe(false);
  });
});

it("reads again what a claim or a read notification changed, whatever was asked of it", async () => {
  relay.mockImplementation(() => Response.json([]));
  const queryClient = new QueryClient();
  const stale = () =>
    queryClient
      .getQueryCache()
      .getAll()
      .map(({ state }) => state.isInvalidated);
  await queryClient.fetchQuery(myMembershipsOptions());
  await queryClient.fetchQuery(myClaimsOptions());
  await queryClient.fetchQuery(notificationsOptions({ query: { limit: 20 } }));
  await queryClient.fetchQuery(unreadOptions());
  await businessChanged(queryClient);
  expect(stale()).toEqual([true, true, false, false]);
  await notificationsRead(queryClient);
  expect(stale()).toEqual([true, true, true, true]);
});

describe("a heart", () => {
  const target = { target_kind: "listing", target_id: "a" } as const;
  const key = interestsQueryKey({ query: { target_kind: "listing" } });

  function heart() {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const hook = renderHook(() => useInterest(target), {
      wrapper: ({ children }) => (
        <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
      ),
    });
    return { ...hook, kept: () => queryClient.getQueryData<unknown[]>(key)?.length };
  }

  it("changes at once and goes back when the service refuses", async () => {
    relay.mockImplementation((call) =>
      call.startsWith("GET") ? Response.json([]) : refusal(404, "no_such_target"),
    );
    const { result, kept } = heart();
    await waitFor(() => expect(result.current.on).toBe(false));
    let refused: (() => void) | undefined;
    vi.stubGlobal("fetch", (_: string, init: RequestInit = {}) =>
      init.method === "PUT"
        ? new Promise((answer) => {
            refused = () => answer(refusal(404, "no_such_target"));
          })
        : Promise.resolve(Response.json([])),
    );
    act(() => result.current.toggle.mutate(true));
    await waitFor(() => expect(result.current.on).toBe(true));
    act(() => refused?.());
    await waitFor(() => expect(result.current.toggle.isError).toBe(true));
    expect(kept()).toBe(0);
  });

  it("does not say it is not kept when nobody knows", async () => {
    relay.mockReturnValue(refusal(503, "unavailable"));
    const { result } = heart();
    await waitFor(() => expect(result.current.readAgain).toBeDefined());
    expect(result.current.on).toBeUndefined();
  });
});

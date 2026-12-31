import type { Session, WebSession } from "@perfectory/web-session";
import { vi } from "vitest";

/** Stands for the shared session package, which has its own tests: `open` answers `held` by its cookie alone. */
export const web = {
  cookieName: "session",
  signInCookieName: "sign-in",
  signedOutCookie: "session=; Path=/; Max-Age=0",
  startSignIn: vi.fn<WebSession["startSignIn"]>(),
  startedFrom: vi.fn<WebSession["startedFrom"]>(),
  finishSignIn: vi.fn<WebSession["finishSignIn"]>(),
  read: vi.fn<WebSession["read"]>(),
  open: vi.fn<WebSession["open"]>(),
  isOwnWrite: vi.fn<WebSession["isOwnWrite"]>(),
  end: vi.fn<WebSession["end"]>(),
  endAll: vi.fn<WebSession["endAll"]>(),
  endOne: vi.fn<WebSession["endOne"]>(),
  browsers: vi.fn<WebSession["browsers"]>(),
  sweep: vi.fn<WebSession["sweep"]>(),
} satisfies WebSession;

export const COOKIE = "session=cookie_1";

export const heldBy = (person: string, accessToken = "first"): Session => ({
  person,
  email: null,
  csrf: "csrf_1",
  endsAt: new Date("2099-01-01"),
  accessToken,
  claims: {},
});

/** A web signed in as `session` (nobody: null), whose token is renewed as "second". */
export function signedInAs(session: Session | null): void {
  web.read.mockImplementation(async (cookie) => (cookie ? session : null));
  web.open.mockImplementation(async (cookie, rejected) =>
    cookie && session
      ? { state: "open", session: rejected ? { ...session, accessToken: "second" } : session }
      : { state: "signed-out" },
  );
  const cookies = [web.signedOutCookie];
  web.end.mockImplementation(async () =>
    session
      ? { session, location: "https://auth.example.test/end", cookies }
      : { session, location: null, cookies },
  );
}

/** For `vi.mock("@perfectory/web-session", ...)`. */
export const mocked = async (original: () => Promise<object>) => ({
  ...(await original()),
  webSession: () => web,
});

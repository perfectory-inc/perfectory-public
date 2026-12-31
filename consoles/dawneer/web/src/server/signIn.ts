import { settings } from "./settings";
import { staff } from "./staff";

/** `answer`, on which the browser drops what a service let it keep, such as a conversation's photos: the next person at it
 * is not to open them. */
export function forgetting(answer: Response): Response {
  answer.headers.set("clear-site-data", '"cache"');
  return answer;
}

/** Sends the browser on, with the cookies it is given. */
export function sent(to: string, cookies: readonly string[]): Response {
  const headers = new Headers({ location: to, "cache-control": "no-store" });
  for (const cookie of cookies) headers.append("set-cookie", cookie);
  return new Response(null, { status: 303, headers });
}

/** `to` as a path of this console, or its first page. */
function ours(to: string | null): string {
  const { origin } = settings();
  const at = to?.startsWith("/") && URL.canParse(to, origin) ? new URL(to, origin) : null;
  // `/.//elsewhere` is read as the path `//elsewhere`, which a browser takes for another host.
  if (at?.origin !== origin || at.pathname.startsWith("//")) return "/";
  return at.pathname + at.search;
}

/** Sends the browser to the issuer, to come back to `to`. `asked`: the cookies of a sign-in the issuer answered for
 * someone who gave their credentials too long ago, who is now asked for them again. */
export async function leave(to: string | null, asked?: readonly string[]): Promise<Response> {
  try {
    const { location, cookies } = await staff().startSignIn({ returnTo: ours(to), askAgain: asked !== undefined });
    // A session that ran out, or was ended elsewhere, had no answer of its own to say it on.
    return forgetting(sent(location, [...(asked ?? []), ...cookies]));
  } catch (error) {
    console.error("[session] a sign-in could not start:", error);
    return sent("/sign-in-failed", asked ?? []);
  }
}

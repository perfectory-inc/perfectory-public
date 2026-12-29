/** A network that changes cuts more than once, a few milliseconds apart. */
const SETTLES_MS = 300;

/**
 * The answer to `ask`, asked once more when none came whole: a phone went from one network to another, or a server that
 * started anew had closed the connection. Only with an `Idempotency-Key` on it: that is done once however often it is
 * asked.
 */
export async function asked(headers: Headers, ask: () => Promise<Response>): Promise<Response> {
  if (!headers.has("idempotency-key")) return ask();
  const whole = async () => {
    const answer = await ask();
    // The connection may also end within the body, after `fetch` has given the answer.
    await answer.clone().arrayBuffer();
    return answer;
  };
  try {
    return await whole();
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
    // Answered the second time, it would leave no trace of why the first was not.
    console.warn("[again]", headers.get("x-request-id"), error);
    await new Promise((settled) => setTimeout(settled, SETTLES_MS));
    return whole();
  }
}

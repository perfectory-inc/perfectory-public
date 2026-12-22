/** When the person is told that their session is about to end unused. */
export const WARN_SECONDS = 120;
/** The person's acts are told to the server at most this often. */
export const SAY_ACTIVE_EVERY_MS = 60_000;

/** When to ask the server again how long the session lives, in ms: another tab may have kept it alive. */
export function nextLook(endsInSeconds: number | undefined): number | false {
  if (endsInSeconds === undefined) return false;
  if (endsInSeconds > WARN_SECONDS) return (endsInSeconds - WARN_SECONDS) * 1000;
  return Math.min(endsInSeconds + 1, 15) * 1000;
}

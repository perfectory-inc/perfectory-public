import { GetWebIdentityTokenCommand, STSClient } from "@aws-sdk/client-sts";
import { env } from "@/lib/env";

/** How long one token is good for: the web's role may ask for no longer (infra/aws service-callers.tf). */
const LASTS_S = 300;
/** A token this close to its end is not sent. */
const SPARE_MS = 60_000;

let held: { token: string; until: number } | undefined;
let asking: Promise<string> | undefined;

async function ask(region: string): Promise<string> {
  try {
    const aws = new STSClient({
      region,
      maxAttempts: 2,
      requestHandler: { connectionTimeout: 2_000, requestTimeout: 3_000 },
    });
    const { WebIdentityToken: token, Expiration: until } = await aws.send(
      new GetWebIdentityTokenCommand({
        Audience: ["member-api"],
        SigningAlgorithm: "ES384",
        DurationSeconds: LASTS_S,
      }),
    );
    if (!token || !until) throw new TypeError("an answer without a token");
    held = { token, until: until.getTime() };
    return token;
  } catch (error) {
    // Its kind alone: what AWS says of a refusal names the account and the role.
    const kind = error instanceof Error ? error.name : typeof error;
    throw new Error(`AWS gave this web's role no token: ${kind}`);
  }
}

/**
 * What this web shows the member service: a token AWS signs for the role its task runs as, good for that service alone.
 * Throws outside AWS and when AWS gives none. Whoever has it is this web until it ends, so nothing prints it.
 */
export async function roleToken(): Promise<string> {
  if (!env.AWS_REGION) throw new Error("this web runs as no role outside AWS");
  if (held && Date.now() + SPARE_MS < held.until) return held.token;
  asking ??= ask(env.AWS_REGION).finally(() => {
    asking = undefined;
  });
  return asking;
}

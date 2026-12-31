import { GetWebIdentityTokenCommand, STSClient } from "@aws-sdk/client-sts";
import { env } from "@/lib/env";

/** How long one token is good for: the web's role may ask for no longer (infra/aws service-callers.tf). */
const LASTS_S = 300;
/** A token this close to its end is not sent. */
const SPARE_MS = 60_000;

let held: { token: string; until: number } | undefined;
let asking: Promise<string | undefined> | undefined;

async function ask(region: string): Promise<string | undefined> {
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
    if (token && until) held = { token, until: until.getTime() };
    return token;
  } catch (error) {
    console.warn("[role-token]", error instanceof Error ? error.name : typeof error);
    return undefined;
  }
}

/**
 * What this web shows the member service: a token AWS signs for the role its task runs as, good for that service alone.
 * Undefined outside AWS and when AWS gave none. Whoever has it is this web until it ends, so nothing prints it.
 */
export async function roleToken(): Promise<string | undefined> {
  if (!env.AWS_REGION) return undefined;
  if (held && Date.now() + SPARE_MS < held.until) return held.token;
  asking ??= ask(env.AWS_REGION).finally(() => {
    asking = undefined;
  });
  return asking;
}

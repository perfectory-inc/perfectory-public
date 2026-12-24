export interface RateLimitBinding {
  name: string;
  namespace_id: string;
  simple: { limit: number; period: number };
}

export function visitorLimits(
  load: unknown,
  policy: { period_seconds: number; visitors_per_address: number },
): { tiles: number; by_pnu: number };

export function rateLimitBinding(contract: unknown, load: unknown, gatewayId: string): RateLimitBinding;

// The per-address limits of the edge Workers (r2-connections.contract.json visitor_rate_limit, W139b), derived from
// the load test's model of one visitor (load-test.contract.json flows.journey) so they follow it. The Workers'
// Wrangler renderers write them into each Worker's rate limiting binding.

/// { tiles, by_pnu }: what one period allows an address at a tile Worker and at a by-PNU Worker: its visitors_per_address
/// visitors, each at their fastest.
export function visitorLimits(load, policy) {
  const journey = load.flows.journey;
  const side = 2 * journey.viewport_radius + 1;
  const cells = side * side;
  const explore = journey.explore;
  // The heaviest look's tiles per unit: open, pan, zoom in, the zoom-outs, then the free exploration.
  const perUnit = cells + side + cells + journey.zoom_out_levels * cells + explore.zoom_out * cells + explore.pan * side +
    explore.zoom_in * cells;
  // One parcel click: the parcel, the panel lanes and the building, as often as the shortest think time allows.
  const perClick = 1 + journey.parcel_lanes.length + (journey.building ? 1 : 0);
  const clicks = Math.ceil(policy.period_seconds / journey.think_seconds[0]);
  const visitors = policy.visitors_per_address;
  return { tiles: visitors * journey.units.length * perUnit, by_pnu: visitors * perClick * clicks };
}

/// The binding a gateway block's Worker gets (Wrangler `ratelimits`), its limit by the gateway's kind.
export function rateLimitBinding(contract, load, gatewayId) {
  const policy = contract.visitor_rate_limit;
  const namespace = policy.namespace_ids[gatewayId];
  if (typeof namespace !== "string" || !/^[1-9][0-9]*$/.test(namespace)) {
    throw new Error(`visitor_rate_limit.namespace_ids names no namespace for ${gatewayId}`);
  }
  if (![10, 60].includes(policy.period_seconds)) throw new Error("visitor_rate_limit.period_seconds is 10 or 60 (Cloudflare)");
  const limits = visitorLimits(load, policy);
  const limit = gatewayId === "vector_tile_gateway" ? limits.tiles : limits.by_pnu;
  return { name: policy.binding, namespace_id: namespace, simple: { limit, period: policy.period_seconds } };
}

export interface VisitorPolicy {
  viewer_address_header: string;
  viewer_address_asn: number;
  ipv6_prefix_bits: number;
}

export function visitorAddress(request: Request, policy: VisitorPolicy): string | null;

export function visitorKey(address: string, policy: VisitorPolicy): string;

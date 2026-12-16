// Fixture for tools/semgrep/rules/product-reads-platform-hosts.yml (`opengrep scan --test`).
import platformHosts from "./platform-hosts.json";

// ruleid: product-reads-platform-hosts
export const written = "https://catalog.perfectory.io";

// ok: product-reads-platform-hosts
export const read = `https://${platformHosts.public.parcel_by_pnu_gateway}`;

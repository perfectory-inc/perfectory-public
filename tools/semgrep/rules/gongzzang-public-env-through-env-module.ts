// Fixture for tools/semgrep/rules/gongzzang-public-env-through-env-module.yml (`opengrep scan --test`). Not compiled.
import { env } from "@/lib/public-env";

// ruleid: gongzzang-public-env-through-env-module
const base = process.env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL;
// ok: gongzzang-public-env-through-env-module
const served = env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL;
// ok: gongzzang-public-env-through-env-module
const mode = process.env.NODE_ENV;

export { base, mode, served };

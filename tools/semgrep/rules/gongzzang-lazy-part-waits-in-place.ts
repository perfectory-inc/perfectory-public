// Fixture for tools/semgrep/rules/gongzzang-lazy-part-waits-in-place.yml (`opengrep scan --test`). Not compiled.
import dynamic from "next/dynamic";

// ruleid: gongzzang-lazy-part-waits-in-place
export const Bare = dynamic(() => import("./part"));
// ruleid: gongzzang-lazy-part-waits-in-place
export const Named = dynamic(() => import("./part").then((loaded) => loaded.Part), { ssr: true });
// ok: gongzzang-lazy-part-waits-in-place
export const Waits = dynamic(() => import("./part"), { loading: () => null });
// ok: gongzzang-lazy-part-waits-in-place
export const Browser = dynamic(() => import("./part"), { ssr: false });

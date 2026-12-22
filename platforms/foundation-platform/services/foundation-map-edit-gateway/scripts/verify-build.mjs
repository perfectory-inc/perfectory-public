import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const prefix = join(tmpdir(), "foundation-map-edit-gateway-build-");
const output = await mkdtemp(prefix);

try {
  const wranglerBin = fileURLToPath(
    new URL("../node_modules/wrangler/bin/wrangler.js", import.meta.url),
  );
  const result = spawnSync(
    process.execPath,
    [wranglerBin, "deploy", "--dry-run", "--outdir", output],
    {
      cwd: new URL("..", import.meta.url),
      encoding: "utf8",
      stdio: "inherit",
      env: { ...process.env, WRANGLER_SEND_METRICS: "false" },
    },
  );
  if (result.error !== undefined) throw result.error;
  if (result.status !== 0) throw new Error(`wrangler dry-run exited ${String(result.status)}`);
} finally {
  await rm(output, { recursive: true, force: true });
}

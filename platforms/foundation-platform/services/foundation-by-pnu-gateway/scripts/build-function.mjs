// Bundles the function infra/aws/by-pnu-function.tf runs: each lane of this source as its Worker is bundled (Wrangler's
// `define`), then the handler over them, into the one file dist/index.mjs. The jobs that plan or apply that stack run it
// first (.github/actions/by-pnu-function), and the tests ask the file it writes.
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { LANES } from "./render-wrangler-config.mjs";

const shared = {
  absWorkingDir: fileURLToPath(new URL("..", import.meta.url)),
  bundle: true,
  format: "esm",
  logLevel: "warning",
  minify: true,
  platform: "node",
  target: "node24",
};
// The public files stay at their Worker, and so do the names it keeps of them (0.7 MB a lane).
const withoutFileNames = {
  name: "without-file-names",
  setup: ({ onLoad }) =>
    onLoad({ filter: /[\\/]src[\\/](documents|originals)\.json$/ }, () => ({ contents: '{"files":[]}', loader: "json" })),
};

export async function buildFunction() {
  await Promise.all(
    LANES.map((lane) =>
      build({
        ...shared,
        entryPoints: ["src/index.ts"],
        outfile: `dist/${lane}.mjs`,
        define: { __FOUNDATION_BY_PNU_LANE__: JSON.stringify(lane) },
        plugins: [withoutFileNames],
      }),
    ),
  );
  const doors = LANES.map((lane, at) => `import * as door${at} from "./dist/${lane}.mjs";`);
  await build({
    ...shared,
    outfile: "dist/index.mjs",
    stdin: {
      resolveDir: shared.absWorkingDir,
      contents: [
        ...doors,
        'import { handlerOf } from "./src/function";',
        `export const handler = handlerOf([${LANES.map((_, at) => `door${at}`)}]);`,
      ].join("\n"),
    },
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await buildFunction();

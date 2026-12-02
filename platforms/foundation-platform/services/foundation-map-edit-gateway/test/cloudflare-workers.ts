// vitest runs the Worker in Node, where the runtime's `cloudflare:workers` module does not exist
// (vitest.config.ts aliases it here). Only what src/index.ts uses: the entrypoint base class keeps
// the context and env it is built with, as the runtime's does.
export class WorkerEntrypoint<Env = unknown> {
  protected ctx: unknown;
  protected env: Env;

  constructor(ctx: unknown, env: Env) {
    this.ctx = ctx;
    this.env = env;
  }
}

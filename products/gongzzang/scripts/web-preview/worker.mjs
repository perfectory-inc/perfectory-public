// Built by `opennextjs-cloudflare build` next to this file (see deploy.sh).
import nextWorker from "./.open-next/worker.js";
import { frontDoorRedirect, relayRequest, sendRelayed } from "./edge-relay.mjs";

export default {
  async fetch(request, env, ctx) {
    const redirect = frontDoorRedirect(request);
    if (redirect) return redirect;
    const relayed = relayRequest(request);
    if (relayed instanceof Request) return sendRelayed(relayed, env);
    if (relayed) return relayed;
    return nextWorker.fetch(request, env, ctx);
  },
};

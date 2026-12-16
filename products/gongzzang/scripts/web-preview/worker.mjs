// Built by `opennextjs-cloudflare build` next to this file (see deploy.sh), which also puts the generated
// platform-hosts.json beside it.
import nextWorker from "./.open-next/worker.js";
import { edgesFrom, frontDoorRedirect, relayRequest } from "./edge-relay.mjs";
import hosts from "./platform-hosts.json";

const EDGES = edgesFrom(hosts);

export default {
  async fetch(request, env, ctx) {
    const redirect = frontDoorRedirect(request, hosts.web_preview);
    if (redirect) return redirect;
    const relayed = relayRequest(request, EDGES);
    if (relayed instanceof Request) return fetch(relayed);
    if (relayed) return relayed;
    return nextWorker.fetch(request, env, ctx);
  },
};

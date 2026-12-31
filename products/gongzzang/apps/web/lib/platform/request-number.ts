import { requestIdOf } from "@perfectory/web-session/request-id";

/** What the edges in front of this web number a request in, the nearest first. */
const EDGES = ["cf-ray", "x-amz-cf-id"];

/** The number of a request made of this web, by which its own log, the services' and the person who asks know it. */
export const numberOf = (headers: Headers) => requestIdOf(headers, EDGES);

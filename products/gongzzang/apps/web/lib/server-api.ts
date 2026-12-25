import ky from "ky";
import { env } from "./env";

/** The Gongzzang API as the server itself calls it. The browser goes through `api` (`./api.ts`). */
export function createServerApi(authHeader?: string) {
  return ky.create({
    prefix: env.GONGZZANG_API_URL,
    timeout: 10000,
    headers: authHeader ? { Authorization: authHeader } : {},
  });
}

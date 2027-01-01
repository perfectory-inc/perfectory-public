import type { NextRequest } from "next/server";
import { leave } from "../../../server/signIn";

export const GET = (request: NextRequest) => leave(request.nextUrl.searchParams.get("to"));

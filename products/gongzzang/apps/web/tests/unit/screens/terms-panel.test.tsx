/** 약관과 동의: 고를 수 있는 약관이 여럿일 때 저마다 켜고 꺼요. */

import { fireEvent, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { TermsPanel } from "@/screens/me/terms-panel";
import { answerPlatform, show } from "../../show";

vi.mock("next/navigation", () => ({ useRouter: () => ({ push: vi.fn() }) }));

it("changes a second consent while the first is still being saved", async () => {
  const free = ["marketing", "third_party"].map((kind) => ({
    terms_id: kind,
    kind,
    title: kind,
    refusal_consequence: "",
  }));
  const sent = answerPlatform((call) => {
    if (call === "POST /me/consents") return new Promise<Response>(() => {});
    if (call.includes("/actions/")) return Response.json({ required: [] });
    return Response.json(call.includes("/me/") ? [] : free);
  });
  show(<TermsPanel />);
  for (const one of await screen.findAllByRole("switch")) fireEvent.click(one);
  await waitFor(() => expect(sent("POST /me/consents")).toHaveLength(2));
});

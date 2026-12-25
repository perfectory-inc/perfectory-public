// @vitest-environment happy-dom
/** @jsxImportSource @perfectory/ui */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { DawneerClient } from "../api/client";
import type { FlowFocus } from "../lib/routes";
import { FlowPage } from "./FlowPage";

afterEach(cleanup);

const runLaneNow = vi.fn(async () => ({ id: "x", lane_id: "load", actor: "x", requested_at: "2026-12-25T00:00:00Z", expires_at: "2026-12-25T01:00:00Z" }));
const client = {
  pipelineGraph: async () => ({
    nodes: [
      { id: "source", type: "source_group", title: "보기 원천" },
      { id: "silver", type: "silver_table", title: "보기 표", table_name: "silver.sample" },
      { id: "gold", type: "gold_table", title: "합친 보기", table_name: "gold.sample" },
    ],
    edges: [
      { id: "a", from: "source", to: "silver" },
      { id: "b", from: "silver", to: "gold" },
    ],
  }),
  lanes: async () => ({ lanes: [{ lane_id: "load", description: "", pipeline_graph_edges: ["a"] }] }),
  catalogEntity: async () => ({ entity: {}, fields: [{ path: "sample_key", native_type: "string" }], upstream: [], downstream: [] }),
  runLaneNow,
} as unknown as DawneerClient;
const show = (focus: FlowFocus | null) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <FlowPage client={client} tab="catalog" focus={focus} />
    </QueryClientProvider>,
  );

describe("데이터 흐름", () => {
  it("opens a dataset with what comes before and after it, and its columns", async () => {
    show({ kind: "dataset", id: "silver" });
    const before = within((await screen.findByRole("heading", { name: "재료 1" })).parentElement as HTMLElement);
    expect(before.getByRole("link").getAttribute("href")).toBe("#/flow/catalog?node=source");
    expect(await screen.findByText("sample_key")).toBeTruthy();
    expect(screen.getByRole("link", { name: "이 자료만 만드는 작업" }).getAttribute("href")).toBe("#/flow/catalog?lane=load");
  });

  it("runs a lane only with a reason, then says until when it starts", async () => {
    const user = userEvent.setup();
    show({ kind: "lane", id: "load" });
    await user.click(await screen.findByRole("button", { name: "지금 돌리기" }));
    const dialog = within(await screen.findByRole("alertdialog"));
    await user.click(dialog.getByRole("button", { name: "지금 돌리기" }));
    expect(runLaneNow).not.toHaveBeenCalled();
    await user.type(dialog.getByLabelText("이유"), " 보기 확인 ");
    await user.click(dialog.getByRole("button", { name: "지금 돌리기" }));
    expect((await screen.findByRole("status")).textContent).toContain("까지 시작합니다");
    expect(runLaneNow).toHaveBeenCalledWith("load", { reason: "보기 확인" });
  });

  it("says so when the address names nothing it knows", async () => {
    show({ kind: "dataset", id: "gone" });
    expect(await screen.findByText("데이터 흐름에 없습니다")).toBeTruthy();
  });
});

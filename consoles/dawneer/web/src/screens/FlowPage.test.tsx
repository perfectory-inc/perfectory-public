// @vitest-environment happy-dom
import type { DataStatus } from "@perfectory/platform/data-catalog";
import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { FlowFocus, FlowTab } from "../lib/routes";
import { refused, serves, shows } from "../testing/serves";
import { FlowPage } from "./FlowPage";

const judged = (more: Partial<DataStatus> = {}): DataStatus => ({
  judged_at: new Date(Date.now() - 125_000).toISOString(),
  current: true,
  sources: {
    a: { name: "나무", state: "failed", why: "자료를 받는 작업이 실패했습니다.", lane: "load", screens: ["검색", "지도", "보기 하나", "보기 둘"] },
    b: { name: "돌", state: "ok", why: "", screens: [], as_of: "2025-12-31" },
    c: { name: "흙", state: "not_collected", why: "보기 까닭입니다.", screens: [] },
  },
  steps: [{ lane: "outbox", name: "보기 알리기", state: "failed", why: "쌓였습니다." }],
  datasets: { silver: "failed" },
  ...more,
});
const dataStatus = vi.fn(() => judged());
const runLaneNow = vi.fn(() => ({ id: "x", lane_id: "load", actor: "x", requested_at: "2026-12-25T00:00:00Z", expires_at: "2026-12-25T01:00:00Z" }));
const pipelineGraph = vi.fn(() => ({
  nodes: [
    { id: "source", type: "source_group", title: "보기 원천" },
    { id: "silver", type: "silver_table", title: "보기 표", table_name: "silver.sample" },
    { id: "gold", type: "gold_table", title: "합친 보기", table_name: "gold.sample" },
  ],
  edges: [
    { id: "a", from: "source", to: "silver" },
    { id: "b", from: "silver", to: "gold" },
  ],
}));
beforeEach(() =>
  serves({
    pipelineGraph,
    awsLanes: () => ({ lanes: [{ lane_id: "load", description: "", pipeline_graph_edges: ["a"] }] }),
    getDataCatalogEntity: () => ({ entity: {}, fields: [{ path: "sample_key", native_type: "string" }], upstream: [], downstream: [] }),
    runLaneNow,
    dataStatus,
  }),
);
const show = (focus: FlowFocus | null, tab: FlowTab = "catalog") => shows(<FlowPage tab={tab} focus={focus} />);

describe("데이터 흐름", () => {
  it("opens a dataset with what comes before and after it, and its columns", async () => {
    show({ kind: "dataset", id: "silver" });
    const before = within((await screen.findByRole("heading", { name: "재료 1" })).parentElement as HTMLElement);
    expect(before.getByRole("link").getAttribute("href")).toBe("/flow/catalog?node=source");
    expect(await screen.findByText("sample_key")).toBeTruthy();
    expect(screen.getByRole("link", { name: "이 자료만 만드는 작업" }).getAttribute("href")).toBe("/flow/catalog?lane=load");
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
    expect(runLaneNow).toHaveBeenCalledWith({ path: { lane_id: "load" }, body: { reason: "보기 확인" } });
  });

  it("says so when the address names nothing it knows", async () => {
    show({ kind: "dataset", id: "gone" });
    expect(await screen.findByText("데이터 흐름에 없습니다")).toBeTruthy();
  });
});

describe("자료 상태", () => {
  it("says every state's count, and a failure as one under the pause", async () => {
    dataStatus.mockReturnValueOnce(judged({ paused: "12월 19일부터 멈춰 두었습니다." }));
    pipelineGraph.mockClear();
    show(null, "status");
    expect(await screen.findByText("자료 3가지: 실패 1, 늦음 0, 일부러 멈춤 0, 확인 전 0, 정상 1, 받지 않음 1")).toBeTruthy();
    expect(screen.getByText("2분 전 확인했습니다. 자동 실행은 12월 19일부터 멈춰 두었습니다.")).toBeTruthy();
    expect(screen.getAllByText("자동 실행은 멈춰 둠")).toHaveLength(1);
    expect(screen.getByText("검색, 보기 둘, 보기 하나 외 1곳")).toBeTruthy();
    expect((await screen.findByRole("link", { name: "나무" })).getAttribute("href")).toBe("/flow/status?lane=load");
    expect(screen.getByText("보기 알리기").closest("a")).toBeNull();
    // The graph is not read for a screen that shows none of it.
    expect(pipelineGraph).not.toHaveBeenCalled();
  });

  it("does not show an old judgement as how things are now", async () => {
    dataStatus.mockReturnValueOnce(judged({ current: false, judged_at: new Date(Date.now() - 3 * 3_600_000).toISOString() }));
    show(null, "status");
    expect(await screen.findByText("지금 확인하지 못했습니다")).toBeTruthy();
    expect(screen.getByText("마지막으로 확인한 때는 3시간 전입니다.")).toBeTruthy();
    expect(screen.queryByText("정상")).toBeNull();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("says so when nothing was ever checked, and when the answer did not come", async () => {
    dataStatus.mockReturnValueOnce(judged({ current: false, judged_at: null }));
    show(null, "status");
    expect(await screen.findByText("아직 한 번도 확인하지 않았습니다.")).toBeTruthy();
    cleanup();
    dataStatus.mockImplementationOnce(() => {
      throw refused(503);
    });
    show(null, "status");
    expect(await screen.findByText("자료 상태를 불러오지 못했습니다")).toBeTruthy();
  });

  it("puts the state beside a dataset only when it was judged just now", async () => {
    show(null);
    expect(await screen.findByRole("columnheader", { name: "상태" })).toBeTruthy();
    expect(screen.getByText("실패")).toBeTruthy();
    cleanup();
    dataStatus.mockReturnValueOnce(judged({ current: false }));
    show(null);
    await screen.findByRole("link", { name: "보기 표" });
    expect(screen.queryByRole("columnheader", { name: "상태" })).toBeNull();
  });
});

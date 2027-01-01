// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import { act } from "../lib/send";
import { ConfirmAction } from "./ConfirmAction";

afterEach(cleanup);

it("keeps the dialog and the memo when the act fails, sends it again under the same key, and closes when it is done", async () => {
  const user = userEvent.setup({ delay: null });
  const write = vi.fn().mockRejectedValueOnce(new Error("이미 끝난 인증입니다.")).mockResolvedValueOnce({ data: undefined });
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <ConfirmAction
          label="거절"
          title="거절할까요?"
          now={[["인증", "보기공장"]]}
          effects={["인증이 끝납니다."]}
          memo="메모"
          onConfirm={(memo) => act(write, { body: { memo } })}
          refusal={(error) => error.message}
        />
      </QueryClientProvider>
    </I18nProvider>,
  );
  await user.click(screen.getByRole("button", { name: "거절" }));
  const confirm = within(screen.getByRole("alertdialog")).getByRole("button", { name: "거절" });
  await user.click(confirm);
  expect(write).not.toHaveBeenCalled();

  await user.type(screen.getByRole("textbox", { name: "메모" }), " 다름 ");
  await user.click(confirm);
  expect((await screen.findByRole("alert")).textContent).toBe("이미 끝난 인증입니다.");
  expect(write).toHaveBeenCalledExactlyOnceWith({ body: { memo: "다름" }, headers: { "Idempotency-Key": expect.any(String) } });

  await user.click(confirm);
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  const [lost, again] = write.mock.calls;
  expect(again).toEqual(lost);
});

it("stays open over what is left to do, and asks for it as a new write", async () => {
  const user = userEvent.setup({ delay: null });
  const write = vi.fn().mockResolvedValueOnce({ data: "일부" }).mockResolvedValueOnce({ data: "모두" });
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <ConfirmAction label="초대" title="초대할까요?" onConfirm={() => act(write, {}, { partly: (answer) => answer === "일부" })} refusal={String} />
      </QueryClientProvider>
    </I18nProvider>,
  );
  await user.click(screen.getByRole("button", { name: "초대" }));
  const press = () => user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "초대" }));
  await press();
  expect(screen.getByRole("alertdialog")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  await press();
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  const [first, rest] = write.mock.calls;
  expect(rest).not.toEqual(first);
});

it("does not act on a state that changed under the open dialog until it is opened again", async () => {
  const user = userEvent.setup({ delay: null });
  const write = vi.fn().mockResolvedValue({ data: undefined });
  const queries = new QueryClient();
  const at = (version: number) => (
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={queries}>
        <ConfirmAction label="공개" title="공개할까요?" effects={[]} seen={version} onConfirm={() => act(write, {})} refusal={String} />
      </QueryClientProvider>
    </I18nProvider>
  );
  const { rerender } = render(at(1));
  const press = (name: string) =>
    user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name }));
  await user.click(screen.getByRole("button", { name: "공개" }));
  rerender(at(2));
  expect(screen.getByRole("alert").textContent).toContain("내용이 바뀌었습니다");
  await press("공개");
  expect(write).not.toHaveBeenCalled();

  await press("취소");
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  await user.click(screen.getByRole("button", { name: "공개" }));
  await press("공개");
  expect(write).toHaveBeenCalledOnce();
});

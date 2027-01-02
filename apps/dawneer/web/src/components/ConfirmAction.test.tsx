// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import { ConfirmAction } from "./ConfirmAction";

afterEach(cleanup);

it("keeps the dialog and the memo when the act fails, and closes when it is done", async () => {
  const user = userEvent.setup({ delay: null });
  const act = vi.fn().mockRejectedValueOnce(new Error("이미 끝난 인증입니다.")).mockResolvedValueOnce(undefined);
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <ConfirmAction
          label="거절"
          title="거절할까요?"
          now={[["인증", "보기공장"]]}
          effects={["인증이 끝납니다."]}
          memo="메모"
          onConfirm={act}
          refusal={(error) => error.message}
        />
      </QueryClientProvider>
    </I18nProvider>,
  );
  await user.click(screen.getByRole("button", { name: "거절" }));
  const confirm = within(screen.getByRole("alertdialog")).getByRole("button", { name: "거절" });
  await user.click(confirm);
  expect(act).not.toHaveBeenCalled();

  await user.type(screen.getByRole("textbox", { name: "메모" }), " 다름 ");
  await user.click(confirm);
  expect((await screen.findByRole("alert")).textContent).toBe("이미 끝난 인증입니다.");
  expect(act).toHaveBeenCalledExactlyOnceWith("다름", "");

  await user.click(confirm);
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(act).toHaveBeenCalledTimes(2);
});

it("does not act on a state that changed under the open dialog until it is opened again", async () => {
  const user = userEvent.setup({ delay: null });
  const act = vi.fn().mockResolvedValue(undefined);
  const queries = new QueryClient();
  const at = (version: number) => (
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={queries}>
        <ConfirmAction label="공개" title="공개할까요?" effects={[]} seen={version} onConfirm={act} refusal={String} />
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
  expect(act).not.toHaveBeenCalled();

  await press("취소");
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  await user.click(screen.getByRole("button", { name: "공개" }));
  await press("공개");
  expect(act).toHaveBeenCalledOnce();
});

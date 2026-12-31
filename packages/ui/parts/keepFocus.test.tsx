import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, test } from "vitest";
import { Button, ConfirmDialog, useKeepFocus } from "../index";

afterEach(cleanup);
const noop = () => {};
const button = (name: string) => screen.getByRole("button", { name });
/** 바뀐 것을 갈고리가 볼 때까지. */
const seen = () => act(async () => {});

function Page({ left }: { left: "both" | "disabled" | "card" | "none" }) {
  useKeepFocus();
  return (
    <main data-testid="page">
      <h1>매물</h1>
      {left === "none" ? null : (
        <div data-testid="card">
          {left === "card" ? null : (
            <Button onPress={noop} disabled={left === "disabled"}>
              공개
            </Button>
          )}
          <Button onPress={noop}>돌려보내기</Button>
        </div>
      )}
    </main>
  );
}

test("useKeepFocus 는 누른 것이 사라지거나 못 누르게 되면 남아 있는 가장 가까운 바깥에 초점을 준다", async () => {
  for (const [left, to] of [
    ["card", "card"],
    ["disabled", "card"],
    ["none", "page"],
  ] as const) {
    const { rerender, unmount } = render(<Page left="both" />);
    button("공개").focus();
    rerender(<Page left={left} />);
    await seen();
    expect(document.activeElement).toBe(screen.getByTestId(to));
    // 떠나면 원래대로 초점을 받지 않는 것이 된다.
    act(() => screen.getByTestId(to).blur());
    expect(screen.getByTestId(to).hasAttribute("tabindex")).toBe(false);
    unmount();
  }
});

test("useKeepFocus 는 스스로 떠난 초점을 도로 데려오지 않는다", async () => {
  const { rerender } = render(<Page left="both" />);
  button("돌려보내기").focus();
  button("돌려보내기").blur();
  rerender(<Page left="card" />);
  await seen();
  expect(document.activeElement).toBe(document.body);
});

test("창을 연 단추가 창과 함께 사라지면 그 단추가 있던 곳이 초점을 받는다", async () => {
  function Ask() {
    useKeepFocus();
    const [state, setState] = useState<"wait" | "ask" | "done">("wait");
    return (
      <div data-testid="card">
        {state === "done" ? "공개했습니다" : <Button onPress={() => setState("ask")}>공개</Button>}
        <ConfirmDialog
          open={state === "ask"}
          title="공개할까요?"
          confirm="하기"
          onClose={noop}
          onConfirm={() => setState("done")}
        />
      </div>
    );
  }
  render(<Ask />);
  button("공개").focus();
  fireEvent.click(button("공개"));
  button("하기").focus();
  fireEvent.click(button("하기"));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId("card")));
});

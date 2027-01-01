// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";

import { ListAndOne, One } from "./ListAndOne";

const push = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({ push }) }));
afterEach(cleanup);

function Page({ first }: { first: boolean }) {
  const [opened, setOpened] = useState(first);
  push.mockImplementation(() => setOpened(false));
  return (
    <ListAndOne
      list={
        <button type="button" onClick={() => setOpened(true)}>
          문의 하나
        </button>
      }
      one={opened && <One title="공장 문의" href="/inquiries">글</One>}
    />
  );
}

it("moves to what was opened, and back to its row when it closes", async () => {
  render(<Page first={false} />);
  const row = screen.getByRole("button", { name: "문의 하나" });
  row.focus();
  fireEvent.click(row);
  expect(document.activeElement?.textContent).toBe("공장 문의");
  const close = screen.getByRole("button", { name: "닫기" });
  close.focus();
  fireEvent.click(close);
  await waitFor(() => expect(document.activeElement).toBe(row));
});

it("leaves the focus alone on a page opened by its address", () => {
  render(<Page first={true} />);
  expect(document.activeElement).toBe(document.body);
});

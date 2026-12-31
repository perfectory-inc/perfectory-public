import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Button, Form } from "../index";

afterEach(cleanup);
const button = (name: string) => screen.getByRole("button", { name });

test("Form 은 다시 그려지기 전에 온 둘째 누름을 받지 않고, 그려진 뒤의 것은 받는다", () => {
  const send = vi.fn();
  const form = (
    <Form onSubmit={send}>
      <Button type="submit">보내기</Button>
    </Form>
  );
  const { rerender } = render(form);
  fireEvent.click(button("보내기"));
  fireEvent.click(button("보내기"));
  expect(send).toHaveBeenCalledOnce();
  rerender(
    <Form onSubmit={send}>
      <Button type="submit">보내기</Button>
    </Form>,
  );
  fireEvent.click(button("보내기"));
  expect(send).toHaveBeenCalledTimes(2);
});

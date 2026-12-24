import { PostForm } from "@gongzzang/ui";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

describe("PostForm", () => {
  it("is sent once, and opens again when the page is come back to", () => {
    const sent = vi.fn((event: Event) => event.preventDefault());
    window.addEventListener("submit", sent);
    render(<PostForm action="/somewhere" submit="보내기" pending="보내는 중" />);
    const button = screen.getByRole<HTMLButtonElement>("button");

    fireEvent.click(button);
    fireEvent.click(button);
    expect(sent).toHaveBeenCalledTimes(1);
    expect(button.disabled).toBe(true);
    expect(button.textContent).toBe("보내는 중");

    const back = new Event("pageshow");
    Object.assign(back, { persisted: true });
    fireEvent(window, back);
    expect(button.disabled).toBe(false);
    expect(button.textContent).toBe("보내기");
    window.removeEventListener("submit", sent);
  });
});

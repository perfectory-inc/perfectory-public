// apps/web/lib/panel/panel-card.test.tsx
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { PanelCard } from "./panel-card";

describe("PanelCard", () => {
  it("calls onClose on ESC keydown", () => {
    const onClose = vi.fn();
    render(
      <PanelCard onClose={onClose} ariaLabel="Panel">
        <div>CONTENT</div>
      </PanelCard>,
    );
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("does not call onClose on ESC when closeOnEscape=false", () => {
    const onClose = vi.fn();
    render(
      <PanelCard onClose={onClose} closeOnEscape={false} ariaLabel="Panel">
        <div>CONTENT</div>
      </PanelCard>,
    );
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("has aria-modal=true and role=dialog", () => {
    render(
      <PanelCard onClose={() => {}} ariaLabel="Parcel summary">
        <div />
      </PanelCard>,
    );
    const dialog = screen.getByRole("dialog", { name: "Parcel summary" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
  });
});

// apps/web/lib/panel/panel-card.tsx
"use client";

import { type ReactNode, useEffect, useRef } from "react";
import { useFocusTrap } from "./focus-trap";

/** One panel's dialog: Spec rule § 9 #14 (focus trap), #15 (ESC), #16 (reduced motion). */
interface PanelCardBaseProps {
  onClose: () => void;
  closeOnEscape?: boolean;
  children: ReactNode;
}

type PanelCardAccessibleName =
  | {
      /** aria-labelledby target id (for screen readers). */
      titleId: string;
      ariaLabel?: never;
    }
  | {
      titleId?: undefined;
      /** Accessible dialog name when the rendered title is not a stable element. */
      ariaLabel: string;
    };

export type PanelCardProps = PanelCardBaseProps & PanelCardAccessibleName;

export function PanelCard({
  onClose,
  closeOnEscape = true,
  children,
  titleId,
  ariaLabel,
}: PanelCardProps) {
  const ref = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  useFocusTrap(ref);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    if (!closeOnEscape) return;

    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onCloseRef.current();
    }
    document.addEventListener("keydown", onKey, { capture: true });
    return () => document.removeEventListener("keydown", onKey, { capture: true });
  }, [closeOnEscape]);

  return (
    <div
      ref={ref}
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      aria-label={titleId ? undefined : ariaLabel}
      tabIndex={-1}
      // motion-safe / motion-reduce: spec § 9 #16
      className="motion-safe:animate-in motion-safe:slide-in-from-right motion-reduce:animate-none flex h-full min-h-0 w-full flex-col overflow-y-auto bg-canvas"
    >
      {children}
    </div>
  );
}

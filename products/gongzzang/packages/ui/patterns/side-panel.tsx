"use client";

import * as DialogPrimitive from "@radix-ui/react-dialog";
import { ChevronLeft, X } from "lucide-react";
import { useTranslations } from "next-intl";
import { type ReactNode, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { Dialog, DialogPortal, DialogTitle } from "../primitives/dialog";

/** From here a panel stands beside the page; below it the panel is the page. Tailwind's `xl`. */
export const WIDE_SCREEN = "(min-width: 1280px)";

function onScreenChange(changed: () => void) {
  const screen = window.matchMedia(WIDE_SCREEN);
  screen.addEventListener("change", changed);
  return () => screen.removeEventListener("change", changed);
}

/** The wide panel's element, for a page that must keep something out from under it. */
export const SIDE_PANEL_ID = "side-panel";

/** Whether the screen is wide; `null` on the server, which cannot know. */
export function useWideScreen(): boolean | null {
  return useSyncExternalStore(
    onScreenChange,
    () => window.matchMedia(WIDE_SCREEN).matches,
    () => null,
  );
}

interface SidePanelProps {
  readonly wide: boolean;
  /** What the panel shows, in a reader's words: its title on a phone, its name to a screen reader. */
  readonly name: string;
  /** Which one it shows. The keyboard follows when it changes. */
  readonly showing: string;
  /** How the reader got here, above the content of a wide panel. */
  readonly path?: ReactNode;
  readonly onClose: () => void;
  readonly children: ReactNode;
}

/**
 * Detail opened from a page that stays: a named region beside the page on a wide screen, where the page is still
 * read and used, and a dialog over all of it on a narrow one. Escape closes the region only from inside it.
 */
export function SidePanel({ wide, name, showing, path, onClose, children }: SidePanelProps) {
  const t = useTranslations("sidePanel");
  const region = useRef<HTMLElement>(null);
  const [opener] = useState(() => document.activeElement);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `showing` is what moves the focus.
  useEffect(() => region.current?.focus({ preventScroll: true }), [wide, showing]);
  useEffect(() => (wide ? () => giveFocus(opener) : undefined), [wide, opener]);

  if (wide) {
    return (
      <section
        ref={region}
        id={SIDE_PANEL_ID}
        aria-label={name}
        tabIndex={-1}
        onKeyDown={(event) => {
          // A dialog opened from here hears Escape first, and says so.
          if (event.key === "Escape" && !event.defaultPrevented) onClose();
        }}
        className="fixed inset-y-0 right-0 z-40 flex flex-col border-l border-hairline bg-canvas shadow-xl outline-none motion-safe:animate-in motion-safe:slide-in-from-right"
      >
        <div className="flex items-center justify-between">
          {path}
          <button type="button" onClick={onClose} aria-label={t("close")} className={BUTTON}>
            <X className="h-5 w-5" />
          </button>
        </div>
        {children}
      </section>
    );
  }
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogPortal>
        <DialogPrimitive.Content
          aria-describedby={undefined}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            giveFocus(opener);
          }}
          className="fixed inset-0 z-50 flex flex-col bg-canvas outline-none motion-safe:animate-in motion-safe:slide-in-from-right"
        >
          <div className="flex items-center border-b border-hairline">
            <button type="button" onClick={onClose} aria-label={t("back")} className={BUTTON}>
              <ChevronLeft className="h-5 w-5" />
            </button>
            <DialogTitle className="text-body-md font-semibold text-ink">{name}</DialogTitle>
          </div>
          {children}
        </DialogPrimitive.Content>
      </DialogPortal>
    </Dialog>
  );
}

const BUTTON =
  "flex h-11 w-11 shrink-0 items-center justify-center rounded-full text-ink hover:bg-surface-cream-strong";

function giveFocus(to: Element | null) {
  if (to instanceof HTMLElement) to.focus({ preventScroll: true });
}

"use client";

import { Menu } from "lucide-react";
import { useTranslations } from "next-intl";
import { type ReactNode, useId, useRef } from "react";

/** A member's own links: in the header's row on a wide screen, behind one button on a phone. */
export function MemberMenu({ children }: { readonly children: ReactNode }) {
  const t = useTranslations("common.nav");
  const id = useId();
  const menu = useRef<HTMLDivElement>(null);
  return (
    <>
      <button
        type="button"
        popoverTarget={id}
        aria-label={t("member")}
        className="flex h-11 w-11 items-center justify-center rounded-full text-ink hover:bg-surface-cream-strong md:hidden"
      >
        <Menu className="h-5 w-5" aria-hidden="true" />
      </button>
      {/* biome-ignore lint/a11y/useKeyWithClickEvents lint/a11y/noStaticElementInteractions: the links and the button inside are what is pressed; this only puts the menu away behind the page they open. */}
      <div
        ref={menu}
        id={id}
        popover="auto"
        onClick={() => {
          if (menu.current?.matches(":popover-open")) menu.current.hidePopover();
        }}
        className="max-md:inset-auto max-md:top-12 max-md:right-2 max-md:m-0 max-md:w-48 max-md:rounded-md max-md:border max-md:border-hairline max-md:bg-canvas max-md:py-1 max-md:shadow-lg md:static md:flex md:items-center md:gap-5 md:bg-transparent"
      >
        {children}
      </div>
    </>
  );
}

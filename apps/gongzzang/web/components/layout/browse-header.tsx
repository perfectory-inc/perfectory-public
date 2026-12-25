import type { ReactNode } from "react";

/** The top of a page that is searched: its title and its search box, which has the whole width of a phone. */
export function BrowseHeader({ title, children }: { title: string; children: ReactNode }) {
  return (
    <header className="flex items-center justify-between gap-6 border-b border-hairline px-4 py-3 md:px-6 md:py-4">
      <h1 className="whitespace-nowrap text-title-lg font-semibold text-ink max-md:sr-only">
        {title}
      </h1>
      <div className="flex-1 md:max-w-md">{children}</div>
    </header>
  );
}

import { ChevronDown } from "lucide-react";
import * as React from "react";
import { cn } from "../lib/utils";

/** The browser's own select, for a form's choice: a phone opens its own wheel or list for it. `className` is the box's. */
export const NativeSelect = React.forwardRef<
  HTMLSelectElement,
  React.SelectHTMLAttributes<HTMLSelectElement>
>(({ className, ...props }, ref) => (
  <span className={cn("relative block w-full", className)}>
    <select
      className={cn(
        "h-10 w-full appearance-none rounded-md border border-input bg-canvas pr-10 pl-3.5 text-body-md text-ink pointer-coarse:h-11",
        "focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary",
        "aria-invalid:border-error disabled:cursor-not-allowed disabled:opacity-50",
      )}
      ref={ref}
      {...props}
    />
    <ChevronDown
      className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-muted"
      aria-hidden="true"
    />
  </span>
));
NativeSelect.displayName = "NativeSelect";

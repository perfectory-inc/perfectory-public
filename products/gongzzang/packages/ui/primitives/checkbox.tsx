import * as React from "react";
import { cn } from "../lib/utils";

/** A checkbox and its words, pressed as one row. `className` is the row's. */
export const Checkbox = React.forwardRef<
  HTMLInputElement,
  Omit<React.InputHTMLAttributes<HTMLInputElement>, "type">
>(({ className, children, ...props }, ref) => (
  <label
    className={cn(
      "flex items-center gap-3 text-body-sm text-ink pointer-coarse:min-h-11",
      className,
    )}
  >
    <input ref={ref} type="checkbox" className="size-5 shrink-0 accent-primary-active" {...props} />
    {children}
  </label>
));
Checkbox.displayName = "Checkbox";

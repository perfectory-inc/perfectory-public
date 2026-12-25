import { Check, Minus } from "lucide-react";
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
    {/* The box and its tick are ours: Safari draws the tick of a box this size past its corner. */}
    <span className="relative size-5 shrink-0">
      <input
        ref={ref}
        type="checkbox"
        className="peer block size-5 appearance-none rounded-sm border border-input bg-canvas checked:border-primary-active checked:bg-primary-active indeterminate:border-primary-active indeterminate:bg-primary-active focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-primary disabled:opacity-50"
        {...props}
      />
      <Check
        aria-hidden="true"
        strokeWidth={3}
        className="pointer-events-none absolute inset-0.5 hidden size-4 text-on-primary peer-checked:block peer-indeterminate:hidden"
      />
      <Minus
        aria-hidden="true"
        strokeWidth={3}
        className="pointer-events-none absolute inset-0.5 hidden size-4 text-on-primary peer-indeterminate:block"
      />
    </span>
    {children}
  </label>
));
Checkbox.displayName = "Checkbox";

import * as React from "react";
import { cn } from "../lib/utils";

/*
 * Input primitive for dense listing and operations forms.
 * 40px height, body-md text. The border thickens to coral on focus.
 */
export type InputProps = React.InputHTMLAttributes<HTMLInputElement>;

export const Input = React.forwardRef<HTMLInputElement, InputProps>(
  ({ className, type, ...props }, ref) => (
    <input
      type={type}
      className={cn(
        "flex h-10 w-full pointer-coarse:h-11 rounded-md border border-input bg-canvas px-3.5 py-2 text-body-md text-ink",
        "placeholder:text-muted",
        "focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary",
        "aria-invalid:border-error disabled:cursor-not-allowed disabled:opacity-50",
        "file:border-0 file:bg-transparent file:text-sm file:font-medium",
        className,
      )}
      ref={ref}
      {...props}
    />
  ),
);
Input.displayName = "Input";

import * as React from "react";
import { cn } from "../lib/utils";

/** A choice of a few, all in sight: the browser's own radio buttons, drawn as the filters' chips. */
export function RadioChips({
  legend,
  hint,
  error,
  className,
  children,
}: {
  legend: React.ReactNode;
  hint?: React.ReactNode;
  error?: string | undefined;
  className?: string;
  children: React.ReactNode;
}) {
  const id = React.useId();
  return (
    <fieldset
      className={cn("flex min-w-0 flex-col gap-2", className)}
      aria-describedby={
        [hint ? `${id}-hint` : "", error ? `${id}-error` : ""].join(" ").trim() || undefined
      }
      data-invalid={error ? "" : undefined}
    >
      <legend className="mb-2 font-medium text-sm leading-none">{legend}</legend>
      <div className="flex flex-wrap gap-2">{children}</div>
      {hint ? (
        <p id={`${id}-hint`} className="text-body-sm text-muted">
          {hint}
        </p>
      ) : null}
      {error ? (
        <p id={`${id}-error`} className="text-body-sm text-error">
          {error}
        </p>
      ) : null}
    </fieldset>
  );
}

/** One of `RadioChips`. */
export const RadioChip = React.forwardRef<
  HTMLInputElement,
  Omit<React.InputHTMLAttributes<HTMLInputElement>, "type">
>(({ children, ...props }, ref) => (
  <label className="relative inline-flex cursor-pointer">
    <input ref={ref} type="radio" className="peer absolute inset-0 appearance-none" {...props} />
    <span
      className={cn(
        "relative inline-flex min-h-10 items-center rounded-full border border-hairline bg-canvas px-4 font-medium text-body text-body-sm transition-colors pointer-coarse:min-h-11",
        "peer-checked:border-ink peer-checked:bg-ink peer-checked:text-canvas",
        "peer-focus-visible:ring-2 peer-focus-visible:ring-primary peer-focus-visible:ring-offset-2",
      )}
    >
      {children}
    </span>
  </label>
));
RadioChip.displayName = "RadioChip";

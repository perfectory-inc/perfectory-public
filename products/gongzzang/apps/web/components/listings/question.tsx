import { useId } from "react";

/** A question of the form with several controls under it; `error`, in place of its hint, is what its answer lacks. */
export function Question({
  legend,
  hint,
  error,
  children,
}: {
  legend: string;
  hint?: string;
  error: string | undefined;
  children: React.ReactNode;
}): React.ReactElement {
  const id = useId();
  return (
    <fieldset
      className="flex min-w-0 flex-col gap-3"
      aria-describedby={error || hint ? id : undefined}
      data-invalid={error ? "" : undefined}
    >
      <legend className="mb-3 font-medium text-body-sm text-ink">{legend}</legend>
      {(error ?? hint) && (
        <p id={id} className={`text-body-sm ${error ? "text-error" : "text-muted"}`}>
          {error ?? hint}
        </p>
      )}
      {children}
    </fieldset>
  );
}

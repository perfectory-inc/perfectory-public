import { type ReactNode, useRef, useState } from "react";

/**
 * A button whose act staff cannot take back. Its dialog (the browser's own) shows how things stand now and what the
 * press does, and takes the act's own memo when it needs one: a memo shared by a list ends up on the wrong row.
 */
export function ConfirmAction({
  label,
  title,
  now,
  effects,
  memo,
  className,
  disabled,
  incomplete = false,
  onConfirm,
  children,
}: {
  label: string;
  title: string;
  now: [name: string, value: ReactNode][];
  effects: ReactNode[];
  memo?: string;
  className: string;
  disabled: boolean;
  /** Something the act needs besides the memo is not chosen yet. */
  incomplete?: boolean;
  onConfirm: (memo: string) => void;
  /** What else the act asks, above the memo. */
  children?: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  // Kept when the act fails; a done one's row leaves the list with it.
  const [written, setWritten] = useState("");
  return (
    <>
      <button type="button" className={className} disabled={disabled} onClick={() => dialog.current?.showModal()}>
        {label}
      </button>
      <dialog
        ref={dialog}
        aria-label={title}
        className="m-auto w-full max-w-lg whitespace-normal rounded-lg bg-white p-5 text-left text-sm text-slate-900 shadow-lg backdrop:bg-black/40"
      >
        {/* `method="dialog"` closes it. Cancel comes before the act, so Enter alone never does it. */}
        <form method="dialog" className="space-y-4">
          <h2 className="text-base font-semibold">{title}</h2>
          <div>
            <h3 className="font-semibold">지금</h3>
            <dl className="mt-1 grid grid-cols-[8rem_1fr] gap-x-3 gap-y-1">
              {now.map(([name, value]) => (
                <div key={name} className="contents">
                  <dt className="text-slate-500">{name}</dt>
                  <dd className="min-w-0 break-words">{value}</dd>
                </div>
              ))}
            </dl>
          </div>
          <div>
            <h3 className="font-semibold">누르면</h3>
            <ul className="mt-1 list-disc space-y-1 pl-5">
              {effects.map((effect, at) => (
                <li key={at}>{effect}</li>
              ))}
            </ul>
          </div>
          {children}
          {memo !== undefined && (
            <label className="block">
              <span className="text-slate-500">{memo}</span>
              <textarea
                className="mt-1 w-full rounded border border-slate-300 p-2"
                rows={3}
                maxLength={2000}
                value={written}
                onChange={(event) => setWritten(event.target.value)}
              />
            </label>
          )}
          <div className="flex justify-end gap-2">
            <button type="submit" className="rounded border border-slate-300 px-3 py-1">
              취소
            </button>
            <button
              type="submit"
              className="rounded bg-slate-900 px-3 py-1 text-white disabled:opacity-40"
              disabled={incomplete || (memo !== undefined && !written.trim())}
              onClick={() => onConfirm(written.trim())}
            >
              {label}
            </button>
          </div>
        </form>
      </dialog>
    </>
  );
}

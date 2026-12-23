import { useRef } from "react";

/** A button whose act staff cannot take back: it asks first, in the browser's own dialog, and acts on the second press. */
export function ConfirmAction({
  label,
  question,
  className,
  disabled,
  onConfirm,
}: {
  label: string;
  question: string;
  className: string;
  disabled: boolean;
  onConfirm: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  return (
    <>
      <button type="button" className={className} disabled={disabled} onClick={() => dialog.current?.showModal()}>
        {label}
      </button>
      <dialog
        ref={dialog}
        aria-label={question}
        className="m-auto max-w-md whitespace-normal rounded-lg bg-white p-5 text-left text-sm text-slate-900 shadow-lg backdrop:bg-black/40"
      >
        <p>{question}</p>
        {/* `method="dialog"` closes it. Cancel comes first, so it holds the focus when the dialog opens. */}
        <form method="dialog" className="mt-4 flex justify-end gap-2">
          <button type="submit" className="rounded border border-slate-300 px-3 py-1">
            취소
          </button>
          <button type="submit" className="rounded bg-slate-900 px-3 py-1 text-white" onClick={onConfirm}>
            {label}
          </button>
        </form>
      </dialog>
    </>
  );
}

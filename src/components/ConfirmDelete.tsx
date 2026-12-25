import { useEffect, useRef } from "react";
import type { KeyboardEvent, ReactNode } from "react";

interface ConfirmDeleteProps {
  name: string;
  /** The button that asked. The keyboard goes back to it after "Keep". */
  opener: HTMLElement;
  /** What goes with it, in words. */
  children: ReactNode;
  onClose: () => void;
  onDelete: () => void;
}

/** The second click of a double click is not meant for what has just come in its place. */
function ignoreClicksForAMoment() {
  const ignore = (event: MouseEvent) => {
    // The keyboard gives clicks without a number.
    if (event.detail === 0) return;
    event.preventDefault();
    event.stopPropagation();
  };
  // Pressing the mouse alone would already move the keyboard off the Keep button.
  for (const kind of ["mousedown", "click"] as const) {
    window.addEventListener(kind, ignore, true);
    setTimeout(() => window.removeEventListener(kind, ignore, true), 300);
  }
}

/**
 * Asks before a delete. "Keep" has the keyboard, and Escape and a click outside keep too. This is
 * not the system's own alert, because on a Mac that gives Return to "Delete" and no key to "Keep".
 */
function ConfirmDelete(props: ConfirmDeleteProps) {
  const { name, opener, children, onClose, onDelete } = props;
  const dialog = useRef<HTMLDialogElement>(null);
  const keepButton = useRef<HTMLButtonElement>(null);
  const deleteButton = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    const shown = dialog.current;
    shown?.showModal();
    ignoreClicksForAMoment();
    keepButton.current?.focus();
    return () => shown?.close();
  }, []);

  /** Closes, and gives the keyboard back. If a delete takes the button away, the page goes on. */
  const close = () => {
    dialog.current?.close();
    ignoreClicksForAMoment();
    opener.focus();
    onClose();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    // The Return that opened the question, still held down, answers nothing.
    if (event.repeat && /^(Enter| )$/.test(event.key)) event.preventDefault();
    // Safari's engine skips buttons with Tab unless the Mac is set to include them.
    if (/^Arrow(Left|Right)$/.test(event.key)) {
      const onKeep = document.activeElement === keepButton.current;
      (onKeep ? deleteButton : keepButton).current?.focus();
    }
  };

  return (
    <dialog
      ref={dialog}
      role="alertdialog"
      aria-labelledby="confirm-title"
      aria-describedby="confirm-text"
      onKeyDown={onKeyDown}
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
      // The dialog's own area is covered by its content, so this is the backdrop.
      onClick={(event) => event.target === event.currentTarget && close()}
      className="m-auto w-full max-w-md rounded-xl p-0 shadow-xl backdrop:bg-black/40"
    >
      <div className="p-6">
        <h2 id="confirm-title" className="font-semibold break-words">
          Delete “{name}”?
        </h2>
        <p id="confirm-text" className="mt-2 text-sm text-gray-700">
          {children} This cannot be undone.
        </p>
        <div className="mt-6 flex justify-end gap-3">
          <button
            ref={keepButton}
            type="button"
            onClick={close}
            className="rounded-lg border border-gray-300 px-4 py-2 text-sm font-medium hover:bg-gray-50"
          >
            Keep
          </button>
          <button
            ref={deleteButton}
            type="button"
            onClick={() => {
              close();
              onDelete();
            }}
            className="rounded-lg bg-red-700 px-4 py-2 text-sm font-medium text-white hover:bg-red-800"
          >
            Delete
          </button>
        </div>
      </div>
    </dialog>
  );
}

export default ConfirmDelete;

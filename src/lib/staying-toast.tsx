import type { ReactNode } from "react";
import toast from "react-hot-toast";

/** A message that is said only once, so it stays until it is closed. */
export function toastUntilClosed(message: ReactNode) {
  toast.success(
    (shown) => (
      <span className="min-w-0 [overflow-wrap:anywhere]">
        {message}{" "}
        <button
          type="button"
          className="font-medium underline"
          onClick={() => toast.dismiss(shown.id)}
        >
          Close
        </button>
      </span>
    ),
    { duration: Infinity },
  );
}

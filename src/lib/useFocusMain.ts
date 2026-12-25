import { useEffect, useRef } from "react";

/**
 * When what had the keyboard went away with this change, go on from the top of the page, not from
 * the top of the window. Nothing happens the first time, or while something still has the keyboard.
 */
export function useFocusMain(change: unknown) {
  const before = useRef(change);
  useEffect(() => {
    if (before.current !== change && document.activeElement === document.body)
      document.querySelector("main")?.focus();
    before.current = change;
  }, [change]);
}

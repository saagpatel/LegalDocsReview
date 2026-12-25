import { createContext, useContext, useEffect, useState } from "react";
import type { ReactNode } from "react";

const Say = createContext<(text: string) => void>(() => {});

/**
 * One live region that is always on the page. Screen readers announce a change in a region they
 * know, not one that arrives together with its text.
 */
export function StatusProvider({ children }: { children: ReactNode }) {
  const [text, setText] = useState("");
  return (
    <Say.Provider value={setText}>
      {children}
      <p role="status" data-testid="status" className="sr-only">
        {text}
      </p>
    </Say.Provider>
  );
}

/** Says what a page waits for, as long as there is something to say. */
export function useStatus(label: string | false | null) {
  const say = useContext(Say);
  useEffect(() => {
    if (!label) return;
    say(label);
    return () => say("");
  }, [label, say]);
}

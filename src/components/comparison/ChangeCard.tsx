import type { TextChange } from "@/types";

function where(change: TextChange): string {
  const page = (n: number | null) => (n ? `page ${n}` : "page not known");
  return `first: ${page(change.page_a)}, second: ${page(change.page_b)}`;
}

/** One change in place: words that went are struck through, words that came are underlined. */
function ChangeCard({
  change,
  number,
}: {
  change: TextChange;
  number: number;
}) {
  return (
    <li className="rounded-lg border border-gray-200 bg-white p-4">
      <h3 className="mb-2 flex flex-wrap items-center gap-x-2 text-xs text-gray-600">
        <span className="font-semibold text-gray-900">Change {number}</span>
        <span>{where(change)}</span>
        {change.moved && (
          <span className="rounded-full bg-blue-50 px-2 py-0.5 text-blue-900">
            Moved: the same words stand in another place
          </span>
        )}
      </h3>
      <p
        className="max-h-80 overflow-y-auto break-words text-sm leading-relaxed text-gray-800"
        tabIndex={0}
        aria-label={`Text of change ${number}`}
        role="group"
      >
        {change.parts.map((part, i) =>
          part.op === "same" ? (
            <span key={i}>{part.text} </span>
          ) : (
            <span key={i}>
              <span className="sr-only">
                {part.op === "removed" ? "Removed: " : "Added: "}
              </span>
              {part.op === "removed" ? (
                <del className="rounded bg-red-100 px-0.5 text-red-900">
                  {part.text}
                </del>
              ) : (
                <ins className="rounded bg-green-100 px-0.5 text-green-900">
                  {part.text}
                </ins>
              )}
              <span className="sr-only">. </span>{" "}
            </span>
          ),
        )}
      </p>
    </li>
  );
}

export default ChangeCard;

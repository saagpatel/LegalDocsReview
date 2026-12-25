import { useEffect, useRef, useState } from "react";
import { Laptop, Send } from "lucide-react";
import outbound from "@/lib/outbound.json";
import { describePrivacy } from "@/lib/privacy";
import type { PrivacyLines, ProviderChoice } from "@/lib/privacy";

interface PrivacyBoxProps {
  choice: ProviderChoice;
  /** What the app uses until the form is saved. */
  saved: ProviderChoice;
  /** `choice` is on its way into the database, so either may apply. */
  saving?: boolean;
}

function Lines({ lines }: { lines: PrivacyLines }) {
  return (
    <dl className="mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-sm text-gray-900">
      <dt className="text-gray-600">Sent</dt>
      <dd>{lines.sends}</dd>
      <dt className="text-gray-600">To</dt>
      <dd className="break-words whitespace-pre-line">{lines.to}</dd>
      <dt className="text-gray-600">When</dt>
      <dd>{outbound.when}</dd>
    </dl>
  );
}

function PrivacyBox({ choice, saved, saving }: PrivacyBoxProps) {
  const next = describePrivacy(choice);
  const now = describePrivacy(saved);
  const unsaved = now.to !== next.to;
  const leaves = now.leavesThisMac || next.leavesThisMac;
  const Icon = leaves ? Send : Laptop;

  // Nobody here knows the moment at which the change is made, so until then both can be true.
  const sentence = saving
    ? unsaved
      ? `Being saved. Until that is done, it can be either: ${now.toShort}, or ${next.toShort}. After that: ${next.toShort}.`
      : `Being saved: ${next.toShort}.`
    : unsaved
      ? `Not saved. After saving: ${next.toShort}. Until then: ${now.toShort}.`
      : `In use now: ${now.toShort}.`;
  // Spoken once the typing stops, not after every letter. The start of a save and how
  // it ended are spoken at once.
  const [spoken, setSpoken] = useState(sentence);
  const wasSaving = useRef(saving);
  useEffect(() => {
    const atOnce = saving || wasSaving.current;
    wasSaving.current = saving;
    const wait = setTimeout(() => setSpoken(sentence), atOnce ? 0 : 1000);
    return () => clearTimeout(wait);
  }, [sentence, saving]);

  return (
    <section
      aria-labelledby="privacy-box-title"
      className={`mt-6 rounded-xl border p-6 ${
        leaves ? "bg-amber-50 border-amber-300" : "bg-white border-gray-200"
      }`}
    >
      <h2
        id="privacy-box-title"
        className="flex items-center gap-2 text-sm font-semibold text-gray-900"
      >
        <Icon className="h-4 w-4 text-gray-600" aria-hidden="true" />
        What leaves this Mac
      </h2>
      <p aria-hidden="true" className="mt-2 text-sm break-words text-gray-900">
        {sentence}
      </p>
      {/* Always the same element, so that screen readers announce each change. */}
      <p role="status" className="sr-only">
        {spoken}
      </p>
      {unsaved && (
        <h3 className="mt-4 text-sm font-semibold">
          {saving ? "Possible until it is saved" : "Until you save"}
        </h3>
      )}
      <Lines lines={now} />
      {unsaved && (
        <>
          <h3 className="mt-4 text-sm font-semibold">
            {saving
              ? "Possible already, and certain once it is saved"
              : "After saving"}
          </h3>
          <Lines lines={next} />
        </>
      )}
    </section>
  );
}

export default PrivacyBox;

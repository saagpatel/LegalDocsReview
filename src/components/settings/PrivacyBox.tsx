import { Laptop, Send } from "lucide-react";
import outbound from "@/lib/outbound.json";
import { describePrivacy } from "@/lib/privacy";
import type { ProviderChoice } from "@/lib/privacy";

interface PrivacyBoxProps {
  choice: ProviderChoice;
  /** What the app uses until the form is saved. */
  saved: ProviderChoice;
}

function PrivacyBox({ choice, saved }: PrivacyBoxProps) {
  const lines = describePrivacy(choice);
  const inUse = describePrivacy(saved);
  const Icon = lines.leavesThisMac ? Send : Laptop;

  return (
    <section
      aria-labelledby="privacy-box-title"
      className={`mt-6 rounded-xl border p-6 ${
        lines.leavesThisMac
          ? "bg-amber-50 border-amber-300"
          : "bg-white border-gray-200"
      }`}
    >
      <h2
        id="privacy-box-title"
        className="flex items-center gap-2 text-sm font-semibold text-gray-900"
      >
        <Icon className="h-4 w-4 text-gray-600" aria-hidden="true" />
        What leaves this Mac
      </h2>
      <dl className="mt-3 grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-sm text-gray-900">
        <dt className="text-gray-600">Sent</dt>
        <dd>{lines.sends}</dd>
        <dt className="text-gray-600">To</dt>
        <dd className="min-w-0 break-words whitespace-pre-line">{lines.to}</dd>
        <dt className="text-gray-600">When</dt>
        <dd>{outbound.when}</dd>
      </dl>
      <p role="status" className="mt-3 text-sm text-gray-600 empty:hidden">
        {inUse.to !== lines.to &&
          `Not saved yet. Until you save, this still applies: ${inUse.to}`}
      </p>
    </section>
  );
}

export default PrivacyBox;

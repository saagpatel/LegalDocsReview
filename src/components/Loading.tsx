import { useStatus } from "@/components/Status";

/** Spins, and says what it waits for. With reduced motion the words take the spinner's place. */
function Loading({ label }: { label: string }) {
  useStatus(label);
  return (
    <div className="flex items-center justify-center h-full">
      <div
        aria-hidden="true"
        className="animate-spin motion-reduce:hidden h-8 w-8 border-2 border-brand-600 border-t-transparent rounded-full"
      />
      <span className="hidden motion-reduce:inline text-sm text-gray-600">
        {label}…
      </span>
    </div>
  );
}

export default Loading;

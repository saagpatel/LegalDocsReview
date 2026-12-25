import { useState } from "react";
import { Link } from "react-router";
import {
  FileText,
  Upload,
  AlertTriangle,
  CheckCircle,
  Clock,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import Loading from "@/components/Loading";
import { useDocuments } from "@/hooks/useDocuments";
import { CONTRACT_TYPE_LABELS, STATUS_LABELS } from "@/types";
import type { Document } from "@/types";

function StatCard({
  label,
  value,
  icon: Icon,
  color,
}: {
  label: string;
  value: number;
  icon: LucideIcon;
  color: string;
}) {
  return (
    <div className="bg-white rounded-xl border border-gray-200 p-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <p className="text-sm text-gray-500">{label}</p>
          <p className="text-3xl font-bold mt-1">{value}</p>
        </div>
        <div className={`p-3 rounded-lg ${color}`}>
          <Icon className="h-6 w-6" aria-hidden="true" />
        </div>
      </div>
    </div>
  );
}

function DocumentRow({ doc }: { doc: Document }) {
  return (
    <Link
      to={`/documents/${doc.id}`}
      className="flex items-center justify-between px-4 py-3 hover:bg-gray-50 transition-colors"
    >
      <div className="flex items-center gap-3">
        <FileText className="h-5 w-5 text-gray-400" aria-hidden="true" />
        <div>
          <p className="text-sm font-medium text-gray-900">{doc.filename}</p>
          <p className="text-xs text-gray-500">
            {CONTRACT_TYPE_LABELS[doc.contract_type]} &middot;{" "}
            {new Date(doc.created_at).toLocaleDateString()}
          </p>
        </div>
      </div>
      <span
        className={`text-xs px-2 py-1 rounded-full ${
          doc.processing_status === "analyzed"
            ? "bg-green-100 text-green-800"
            : doc.processing_status === "error"
              ? "bg-red-100 text-red-800"
              : "bg-gray-100 text-gray-600"
        }`}
      >
        {STATUS_LABELS[doc.processing_status]}
      </span>
    </Link>
  );
}

/** At most this many baselines are listed at first, so that the recent documents stay in reach. */
const FIRST_BASELINES = 5;

function BaselineList({ baselines }: { baselines: Document[] }) {
  const [all, setAll] = useState(false);
  return (
    <div className="mb-6 bg-white rounded-xl border border-gray-200">
      <div className="flex items-center justify-between gap-4 px-4 py-3 border-b border-gray-200">
        <div>
          <h2 className="font-semibold">Baselines</h2>
          <p className="text-xs text-gray-600">
            Contracts to compare others with.
          </p>
        </div>
        {baselines.length > FIRST_BASELINES && (
          // Above the list, so that it stays where it is when the list grows.
          <button
            type="button"
            aria-expanded={all}
            onClick={() => setAll(!all)}
            className="shrink-0 rounded-lg px-3 py-2 text-sm text-brand-600 hover:bg-gray-50"
          >
            {all ? "Show fewer" : `Show all baselines (${baselines.length})`}
          </button>
        )}
      </div>
      <div className="divide-y divide-gray-100">
        {baselines.slice(0, all ? undefined : FIRST_BASELINES).map((doc) => (
          <DocumentRow key={doc.id} doc={doc} />
        ))}
      </div>
    </div>
  );
}

function Dashboard() {
  const { documents, stats, loading, error } = useDocuments();

  if (loading) {
    return <Loading label="Loading documents" />;
  }

  if (error) {
    return (
      <div className="p-8">
        <div role="alert" className="bg-red-50 text-red-700 p-4 rounded-lg">
          Failed to load dashboard: {error}
        </div>
      </div>
    );
  }

  const baselines = documents.filter((d) => d.is_baseline);
  const others = documents.filter((d) => !d.is_baseline);

  return (
    <div className="p-8 max-w-6xl">
      <div className="flex items-center justify-between mb-8">
        <div>
          <h1 className="text-2xl font-bold">Dashboard</h1>
          <p className="text-gray-500 mt-1">
            Overview of your document reviews
          </p>
        </div>
        <Link
          to="/upload"
          className="flex items-center gap-2 bg-brand-600 text-white px-4 py-2 rounded-lg hover:bg-brand-700 transition-colors text-sm font-medium"
        >
          <Upload className="h-4 w-4" aria-hidden="true" />
          Upload Document
        </Link>
      </div>

      <div className="grid grid-cols-4 gap-4 mb-8">
        <StatCard
          label="Total Documents"
          value={stats?.total ?? 0}
          icon={FileText}
          color="bg-brand-50 text-brand-600"
        />
        <StatCard
          label="Analyzed"
          value={stats?.analyzed ?? 0}
          icon={CheckCircle}
          color="bg-green-50 text-green-600"
        />
        <StatCard
          label="Pending"
          value={stats?.pending ?? 0}
          icon={Clock}
          color="bg-yellow-50 text-yellow-600"
        />
        <StatCard
          label="Failed"
          value={stats?.failed ?? 0}
          icon={AlertTriangle}
          color="bg-red-50 text-red-600"
        />
      </div>

      {baselines.length > 0 && <BaselineList baselines={baselines} />}

      <div className="bg-white rounded-xl border border-gray-200">
        <div className="px-4 py-3 border-b border-gray-200">
          <h2 className="font-semibold">Recent Documents</h2>
          {baselines.length === 0 && documents.some((d) => d.raw_text) && (
            <p className="text-xs text-gray-600">
              To list a contract first in Comparison, open it and choose “Use as
              baseline”.
            </p>
          )}
        </div>
        {others.length === 0 && baselines.length > 0 ? (
          <p className="px-4 py-6 text-sm text-gray-600">
            No other documents yet
          </p>
        ) : documents.length === 0 ? (
          <div className="p-12 text-center">
            <FileText
              className="h-12 w-12 text-gray-300 mx-auto mb-4"
              aria-hidden="true"
            />
            <p className="text-gray-500">No documents yet</p>
            <Link
              to="/upload"
              className="text-brand-600 hover:text-brand-700 text-sm font-medium mt-2 inline-block"
            >
              Upload your first document
            </Link>
          </div>
        ) : (
          <div className="divide-y divide-gray-100">
            {others.slice(0, 10).map((doc) => (
              <DocumentRow key={doc.id} doc={doc} />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

export default Dashboard;

import { useEffect, useRef, useState, useCallback } from "react";
import { Settings as SettingsIcon, Save } from "lucide-react";
import toast from "react-hot-toast";
import Loading from "@/components/Loading";
import PrivacyBox from "@/components/settings/PrivacyBox";
import {
  getProviderChoice,
  saveProviderChoice,
  setSetting,
} from "@/lib/commands";
import { hostOf } from "@/lib/privacy";
import type { ProviderChoice } from "@/lib/privacy";

// The same as in src-tauri/src/ai/factory.rs.
const DEFAULTS: ProviderChoice = {
  provider: "ollama",
  ollamaUrl: "http://localhost:11434",
  ollamaModel: "llama3",
};

// Outlives the page: one that is opened again waits for a save that still runs, or it would show the
// choice from before.
let lastSave: Promise<unknown> = Promise.resolve();

const reason = (err: unknown) =>
  err instanceof Error ? err.message : String(err);

function Settings() {
  const [aiProvider, setAiProvider] = useState(DEFAULTS.provider);
  const [ollamaUrl, setOllamaUrl] = useState(DEFAULTS.ollamaUrl);
  const [ollamaModel, setOllamaModel] = useState(DEFAULTS.ollamaModel);
  const choice: ProviderChoice = {
    provider: aiProvider,
    ollamaUrl,
    ollamaModel,
  };
  // Null while nobody knows what is stored. Then the box about it is not shown.
  const [saved, setSaved] = useState<ProviderChoice | null>(null);
  // What is being saved right now.
  const [saving, setSaving] = useState<ProviderChoice | null>(null);
  const busy = useRef(false);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    lastSave
      .then(getProviderChoice)
      .then((stored) => {
        setSaved(stored);
        setAiProvider(stored.provider);
        setOllamaUrl(stored.ollamaUrl);
        setOllamaModel(stored.ollamaModel);
      })
      .catch((err) => toast.error(`Failed to load settings: ${reason(err)}`))
      .finally(() => setLoading(false));
  }, []);

  const handleSave = useCallback(async () => {
    if (aiProvider === "ollama" && !hostOf(ollamaUrl)) {
      toast.error(
        "Not saved. The Ollama URL must start with http:// or https:// and name a computer, for example http://localhost:11434.",
      );
      return;
    }
    // For a double click. After that the button waits until this save is done, and what was changed
    // since then stays "Not saved".
    if (busy.current) return;
    busy.current = true;
    const next = { provider: aiProvider, ollamaUrl, ollamaModel };
    setSaving(next);
    const save = saveProviderChoice(next);
    lastSave = save.catch(() => {});
    try {
      await save;
      toast.success("Settings saved");
    } catch (err) {
      toast.error(`Not saved: ${reason(err)}`);
    }
    // Read again, so that the box says what is stored and not what should be.
    setSaved(await getProviderChoice().catch(() => null));
    setSaving(null);
    busy.current = false;
  }, [aiProvider, ollamaUrl, ollamaModel]);

  if (loading) {
    return <Loading label="Loading settings" />;
  }

  return (
    <div className="p-8 max-w-2xl">
      <div className="flex items-center gap-3 mb-8">
        <SettingsIcon className="h-6 w-6 text-gray-400" aria-hidden="true" />
        <h1 className="text-2xl font-bold">Settings</h1>
      </div>

      <div className="bg-white rounded-xl border border-gray-200 p-6 space-y-6">
        <div>
          <label
            htmlFor="ai-provider"
            className="block text-sm font-medium text-gray-700 mb-2"
          >
            AI Provider
          </label>
          <select
            id="ai-provider"
            value={aiProvider}
            onChange={(e) => setAiProvider(e.target.value)}
            className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-brand-500 focus:border-transparent"
          >
            <option value="ollama">Ollama</option>
            <option value="claude">Claude API</option>
            <option value="openai">OpenAI API</option>
          </select>
        </div>

        {aiProvider === "ollama" && (
          <>
            <div>
              <label
                htmlFor="ollama-url"
                className="block text-sm font-medium text-gray-700 mb-2"
              >
                Ollama URL
              </label>
              <input
                id="ollama-url"
                type="text"
                value={ollamaUrl}
                onChange={(e) => setOllamaUrl(e.target.value)}
                className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-brand-500 focus:border-transparent"
                placeholder="http://localhost:11434"
              />
            </div>
            <div>
              <label
                htmlFor="ollama-model"
                className="block text-sm font-medium text-gray-700 mb-2"
              >
                Model
              </label>
              <input
                id="ollama-model"
                type="text"
                value={ollamaModel}
                onChange={(e) => setOllamaModel(e.target.value)}
                className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-brand-500 focus:border-transparent"
                placeholder="llama3"
              />
            </div>
          </>
        )}

        {aiProvider === "claude" && (
          <div>
            <label
              htmlFor="claude-key"
              className="block text-sm font-medium text-gray-700 mb-2"
            >
              Claude API Key
            </label>
            <input
              id="claude-key"
              aria-describedby="claude-key-note"
              type="password"
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-brand-500 focus:border-transparent"
              placeholder="sk-ant-..."
              onChange={(e) => setSetting("claude_api_key", e.target.value)}
            />
            <p id="claude-key-note" className="text-xs text-gray-500 mt-1">
              Stored on this Mac, not encrypted
            </p>
          </div>
        )}

        {aiProvider === "openai" && (
          <div>
            <label
              htmlFor="openai-key"
              className="block text-sm font-medium text-gray-700 mb-2"
            >
              OpenAI API Key
            </label>
            <input
              id="openai-key"
              aria-describedby="openai-key-note"
              type="password"
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-brand-500 focus:border-transparent"
              placeholder="sk-..."
              onChange={(e) => setSetting("openai_api_key", e.target.value)}
            />
            <p id="openai-key-note" className="text-xs text-gray-500 mt-1">
              Stored on this Mac, not encrypted
            </p>
          </div>
        )}
      </div>

      {saved && (
        <PrivacyBox
          choice={saving ?? choice}
          saved={saved}
          saving={saving !== null}
        />
      )}

      <button
        onClick={handleSave}
        disabled={saving !== null}
        className="mt-6 flex items-center gap-2 bg-brand-600 text-white px-6 py-2.5 rounded-lg font-medium hover:bg-brand-700 disabled:opacity-50 transition-colors text-sm"
      >
        <Save className="h-4 w-4" aria-hidden="true" />
        {saving ? "Saving..." : "Save Settings"}
      </button>
    </div>
  );
}

export default Settings;

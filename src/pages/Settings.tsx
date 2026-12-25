import { useEffect, useState, useCallback } from "react";
import { Settings as SettingsIcon, Save } from "lucide-react";
import toast from "react-hot-toast";
import Loading from "@/components/Loading";
import PrivacyBox from "@/components/settings/PrivacyBox";
import { getSetting, setSetting } from "@/lib/commands";
import { hostOf } from "@/lib/privacy";
import type { ProviderChoice } from "@/lib/privacy";

// The same as create_provider in the Rust commands.
const DEFAULTS: ProviderChoice = {
  provider: "ollama",
  ollamaUrl: "http://localhost:11434",
  ollamaModel: "llama3",
};

async function readSaved(): Promise<ProviderChoice> {
  const [provider, ollamaUrl, ollamaModel] = await Promise.all([
    getSetting("ai_provider"),
    getSetting("ollama_url"),
    getSetting("ollama_model"),
  ]);
  return {
    provider: provider ?? DEFAULTS.provider,
    ollamaUrl: ollamaUrl ?? DEFAULTS.ollamaUrl,
    ollamaModel: ollamaModel ?? DEFAULTS.ollamaModel,
  };
}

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
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    readSaved()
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
    // Wait for all three, also when one fails, so that what is read below is what stays.
    const results = await Promise.allSettled([
      setSetting("ai_provider", aiProvider),
      setSetting("ollama_url", ollamaUrl),
      setSetting("ollama_model", ollamaModel),
    ]);
    const failed = results.find((result) => result.status === "rejected");
    if (failed) {
      toast.error(`Failed to save: ${reason(failed.reason)}`);
    } else {
      toast.success("Settings saved");
    }
    // Read again, because a save that failed can have stored a part.
    setSaved(await readSaved().catch(() => null));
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

      {saved && <PrivacyBox choice={choice} saved={saved} />}

      <button
        onClick={handleSave}
        className="mt-6 flex items-center gap-2 bg-brand-600 text-white px-6 py-2.5 rounded-lg font-medium hover:bg-brand-700 transition-colors text-sm"
      >
        <Save className="h-4 w-4" aria-hidden="true" />
        Save Settings
      </button>
    </div>
  );
}

export default Settings;

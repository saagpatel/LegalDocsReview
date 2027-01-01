<!-- portfolio-context:start -->

# Portfolio Context

## What This Project Is

LegalDocsReview is a native desktop app for reviewing contracts and legal documents. It uses Tauri, React, and Rust to ingest PDFs and extract text locally; clause extraction, risk scoring and report summaries require an AI provider; document comparison runs word by word on the computer without one. PDFs are stored in the app data directory; extracted text and analysis results are stored in a local SQLite database. OpenAI and Claude receive document text and extracted clauses for analysis, never for a comparison; Ollama can run locally.

## Current State

All core sprints (1–6) are complete — AI integration (OpenAI, Claude, local Ollama), risk scoring, document comparison, template management, report generation, and SQLite storage. The report Open File action is not implemented; the app is pending code-signing and distribution before a public release.

## Stack

| Layer         | Technology                                                                 |
| ------------- | -------------------------------------------------------------------------- |
| Desktop shell | Tauri 2                                                                    |
| Frontend      | React, TypeScript, Vite, Tailwind CSS                                      |
| Backend       | Rust — PDF text extraction, clause parsing, risk logic                     |
| AI providers  | OpenAI Chat Completions API, Anthropic Claude Messages API, Ollama (local) |
| Storage       | SQLite via rusqlite (local app data dir)                                   |
| Testing       | Vitest                                                                     |

## How To Run

```bash
# Run in browser (frontend only)
pnpm dev

# Run full desktop app (Tauri + Rust backend)
pnpm tauri dev
```

AI-assisted features require an OpenAI or Anthropic API key, or a locally running Ollama instance, configured in **Settings**.

## Known Risks

- This repo only has minimum-viable recovery context today; deeper handoff details may still live in the README and supporting docs.

## Next Recommended Move

Use this context plus the README and supporting docs to resume the next active task, then promote the repo beyond minimum-viable by capturing a dedicated handoff, roadmap, or discovery artifact.

<!-- portfolio-context:end -->

<!-- comm-contract:start -->

## Communication Contract

- Inherit global Codex communication and reporting rules from `~/.codex/AGENTS.override.md` and `~/.codex/policies/communication/BigPictureReportingV1.md`.
- Repo-specific instructions below add project constraints only; do not restate global voice or status-reporting rules here.
<!-- comm-contract:end -->

## Inherited Operating Rules

- Inherit global git, review/fix, testing, docs, skill-use, and reporting gates from `~/.codex/AGENTS.md` and active session instructions.
- Use `.codex/verify.commands` and `.codex/scripts/run_verify_commands.sh` as this repo-local verification authority when present.
- Add repo-specific constraints here only when this project has instructions that differ from global Codex defaults.

## Change log

- A change that users should read about adds its own note and leaves `CHANGELOG.md` alone. `python3 scripts/changelog.py path fixed` prints the file name for your branch; write the entry there as it should read in the log. See `changes/README.md`.
- At release, `python3 scripts/changelog.py build --dry-run` shows the section, and `build` writes it under `[Unreleased]`.

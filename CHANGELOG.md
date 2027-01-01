# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- The default OpenAI model is `gpt-6-luna` instead of `gpt-4o`, which OpenAI shuts down on January 14, 2027. Reasoning is turned off for it. No call to the real model has been made yet

### Added

- Deleting a document asks first and says what goes with it
- "Use as baseline" on a template copies it into the contracts, marked as a baseline, so that others can be compared with it

### Fixed

- Deleting a document deletes the text files of its reports too, also those with the short names of earlier versions. The app names a report file that is still there
- A document is deleted before its PDF, and only the PDF that the app has named after it in its own folder goes along. A PDF from an earlier version, which two documents can share, is kept, and so is every PDF on Windows. The app says where they were stored, and when a PDF of the same name is still in its own folder
- When a document or template is deleted, its records and all freed space in the app's database are overwritten. Before, the text stayed readable there until the space was used again. Saved comparisons with a template keep what they quote from it. When cleaning up has to wait, the app says so
- The app finds the PDF of an uploaded document by the document's id in its own data folder. So a copy of the data folder reads its own files, and an upload lands in the right folder even if that is moved meanwhile
- A document whose reading was cut short, because the app was closed or for a reason that may pass, is read when it is opened. If its PDF is gone, the app says so
- A document is deleted in the database before its PDF is removed, so a delete that fails leaves both
- A document no longer gets the text or the pages of another PDF that has taken the place of its own. The app says that the stored PDF is not the uploaded one
- On macOS and Linux the app takes its lock in the data folder that it has opened. A link or a pipe in place of the lock file is refused
- On macOS and Linux the app no longer starts when its data folder was moved or replaced by another one while it started
- On macOS and Linux the text file of a report is written, and removed again after an error, in the data folder that the app has opened. A link in place of the folder `reports` is refused
- Comparisons that name a deleted document go with it, because they quote it, also those that earlier versions left behind
- The text file of a new report is named after the whole report id and never replaces another one. On macOS and Linux only its owner can read it
- When an upload ends after you have gone to another page, the app stays there
- Each upload keeps a PDF of its own, so deleting one document no longer removes the file of another that was uploaded since
- An analysis no longer waits for ever for an answer: it ends after 10 minutes with OpenAI and Claude, after 60 minutes with Ollama, and after 30 seconds when Ollama does not even say its version
- The same contract is analyzed only once at a time, so an older run no longer replaces a newer result
- A part of a contract counts as read only when the model named a clause in it; an answer such as "Not specified" is none. A clause that may have been cut in two between two parts is told
- An older result in which a part of the reading had failed, or that named no clause at all, no longer says that the whole contract was read

## [0.1.0] - 2026-02-17

### Added

- PDF ingestion and local text extraction (Rust backend)
- Clause extraction and risk scoring with visual breakdowns
- Side-by-side document comparison (file-level and section-level)
- Analysis templates for reusable review workflows
- Exportable review reports
- AI-assisted analysis via OpenAI, Anthropic Claude, and local Ollama
- Local SQLite storage for documents and analysis. The AI provider you choose receives the contract's text; with Ollama on your own computer it stays there, unless you use one of Ollama's cloud models, and an Ollama address on another computer sends it to that one
- Workspace cleanup and lean-mode developer scripts

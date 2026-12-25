# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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

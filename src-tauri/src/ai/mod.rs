pub(crate) mod context;
mod factory;
mod until_changed;
mod http;
mod provider;
mod types;
pub(crate) mod prompts;
mod ollama;
mod claude;
mod openai;

pub(crate) use provider::AiProvider;
pub(crate) use types::*;
pub(crate) use factory::{create_provider, recipient};
pub(crate) use until_changed::stop_what_is_running;
#[cfg(test)]
pub(crate) use {claude::ClaudeProvider, ollama::OllamaProvider, openai::OpenAiProvider};

#[cfg(test)]
mod guard_tests;

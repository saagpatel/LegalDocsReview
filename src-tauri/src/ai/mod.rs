pub(crate) mod context;
mod factory;
mod http;
mod provider;
mod types;
pub(crate) mod prompts;
mod ollama;
mod claude;
mod openai;

pub(crate) use provider::AiProvider;
pub(crate) use types::*;
pub(crate) use factory::create_provider;
#[cfg(test)]
pub(crate) use {claude::ClaudeProvider, ollama::OllamaProvider, openai::OpenAiProvider};

#[cfg(test)]
mod guard_tests;

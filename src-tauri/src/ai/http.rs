//! The one place that builds the HTTP client for the AI providers.

use reqwest::{redirect::Policy, Client, Url};
use std::net::IpAddr;

/// `localhost`, `127.x.x.x` and `::1`. Every other name or address may be another machine.
fn is_this_mac(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare == "localhost" || bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The client for requests to `address`. It never follows a redirect, which would take the contract
/// to an address nobody chose. A server on this Mac is also asked without the system's proxy, so
/// that nothing on the way there leaves the Mac.
pub(super) fn client_for(address: &str) -> Client {
    let mut builder = Client::builder().redirect(Policy::none());
    if Url::parse(address).is_ok_and(|url| url.host_str().is_some_and(is_this_mac)) {
        builder = builder.no_proxy();
    }
    builder.build().expect("the HTTP client cannot be set up")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{AiProvider, ContractType, OllamaProvider};
    use crate::testsupport::mock_ollama::{read_request, MockOllama};
    use std::io::Write;
    use std::sync::Arc;

    fn mock() -> MockOllama {
        MockOllama::start(
            Some(32768),
            Arc::new(|_| r#"{"parties": [], "clauses": []}"#.to_string()),
        )
    }

    fn paths(server: &MockOllama) -> Vec<String> {
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// A server that answers every request with a redirect to the same path at `target`.
    fn redirect_to(target: &str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let target = target.to_string();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let Some((path, _)) = read_request(&mut stream) else {
                    continue;
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 307 X\r\nLocation: {target}{path}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        url
    }

    #[test]
    fn only_loopback_addresses_are_this_mac() {
        for address in [
            "http://localhost:11434",
            "http://LOCALHOST",
            "http://127.0.0.1:11434",
            "http://127.8.9.1",
            "http://[::1]:11434",
        ] {
            assert!(
                is_this_mac(Url::parse(address).unwrap().host_str().unwrap()),
                "{address}"
            );
        }
        for address in [
            "http://192.168.1.5:11434",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "http://0.0.0.0:11434",
            "http://[2001:db8::1]",
            "http://ollama",
        ] {
            assert!(
                !is_this_mac(Url::parse(address).unwrap().host_str().unwrap()),
                "{address}"
            );
        }
    }

    /// Runs in a process of its own, started by the test below, because a proxy setting in the
    /// environment would reach every other test too.
    #[tokio::test]
    #[ignore = "started by a_proxy_never_sees_a_request_to_this_mac"]
    async fn asks_with_a_proxy_setting() {
        let ollama = mock();
        let provider = OllamaProvider::new(ollama.url.clone(), "llama3".to_string());
        provider
            .extract_clauses("A short lease.", &ContractType::Lease)
            .await
            .unwrap();
        assert_eq!(
            paths(&ollama),
            ["/api/version", "/api/show", "/api/generate"]
        );
        // An address elsewhere does use the proxy, which shows that the setting works.
        let _ = client_for("http://ollama.example")
            .get("http://ollama.example/")
            .send()
            .await;
    }

    #[test]
    fn a_proxy_never_sees_a_request_to_this_mac() {
        let proxy = mock();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args([
            "--exact",
            "ai::http::tests::asks_with_a_proxy_setting",
            "--ignored",
        ]);
        for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
            child.env(name, &proxy.url);
        }
        child.env_remove("NO_PROXY").env_remove("no_proxy");
        let out = child.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
        assert_eq!(paths(&proxy), ["http://ollama.example/"]);
    }

    #[tokio::test]
    async fn no_client_follows_a_redirect() {
        let elsewhere = mock();
        let redirecting = redirect_to(&elsewhere.url);
        for address in [
            "http://localhost:11434",
            "http://192.168.1.5:11434",
            "https://api.anthropic.com/v1/messages",
            "https://api.openai.com/v1/chat/completions",
        ] {
            let reply = client_for(address)
                .post(&redirecting)
                .body("a contract")
                .send()
                .await
                .unwrap();
            assert_eq!(reply.status().as_u16(), 307, "{address}");
        }
        assert!(
            paths(&elsewhere).is_empty(),
            "a request went on to another address"
        );
    }

    #[tokio::test]
    async fn an_ollama_that_redirects_is_refused_with_the_address_it_named() {
        let elsewhere = mock();
        let provider = OllamaProvider::new(redirect_to(&elsewhere.url), "llama3".to_string());
        let err = provider
            .extract_clauses("A short lease.", &ContractType::Lease)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(&elsewhere.url), "{err}");
        assert!(
            paths(&elsewhere).is_empty(),
            "a request went on to another address"
        );
    }
}

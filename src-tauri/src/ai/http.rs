//! The one place that builds the HTTP client for the AI providers.

use reqwest::{header::LOCATION, redirect::Policy, Client, Response, Url};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult};

fn is_localhost_name(host: &str) -> bool {
    let name = host.strip_suffix('.').unwrap_or(host);
    name == "localhost" || name.ends_with(".localhost")
}

/// `localhost` and names under it, `127.x.x.x`, `::1`, and `0.0.0.0`, which also leads here. Every
/// other name or address may be another machine. `src/lib/this-mac.examples.json` lists examples.
fn is_this_mac(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    is_localhost_name(host)
        || bare.parse::<IpAddr>().is_ok_and(|ip| {
            let ip = ip.to_canonical();
            ip.is_loopback() || ip.is_unspecified()
        })
}

/// How long one answer may take, from the question to its last word. A model on this Mac may write for
/// a long time, and nothing arrives before it is done.
pub(super) const ONLINE_ANSWER: Duration = Duration::from_secs(10 * 60);
pub(super) const OLLAMA_ANSWER: Duration = Duration::from_secs(60 * 60);
/// For questions that need no model, such as the version.
pub(super) const QUICK_ANSWER: Duration = Duration::from_secs(30);

/// The error for a request that was started at `since` and failed. After a timeout the next request
/// would most likely wait as long, so that ends the whole work.
pub(super) fn request_failed(what: &str, e: &reqwest::Error, since: Instant, limit: Duration) -> AppError {
    if !e.is_timeout() {
        return AppError::AiProvider(format!("{what}: {e}"));
    }
    AppError::Stopped(timed_out(since.elapsed(), limit))
}

/// The message of an answer that says there was an error. One that breaks off is an error like any other
/// answer that does.
pub(super) async fn error_message(who: &str, response: Response, since: Instant, limit: Duration) -> AppResult<String> {
    let what = format!("{who} returned {} without a full message", response.status());
    response.text().await.map_err(|e| request_failed(&what, &e, since, limit))
}

/// The system also calls it a timeout when the network is gone, long before `limit`.
fn timed_out(waited: Duration, limit: Duration) -> String {
    if waited < limit {
        return "Stopped, because the connection timed out. Nothing more is sent.".to_string();
    }
    let named = if limit < Duration::from_secs(60) {
        format!("{} seconds", limit.as_secs())
    } else {
        format!("{} minutes", limit.as_secs() / 60)
    };
    // A smaller model only helps when a model is writing the answer.
    let more = if limit == QUICK_ANSWER { "" } else { " A smaller or faster model may answer in time." };
    format!("Stopped, because no full answer came within {named}, the limit for each answer. Nothing more is sent.{more}")
}

/// The client for requests to `address`, which waits at most `limit` for an answer. It never follows
/// a redirect, which would take the contract to an address nobody chose. A server on this Mac is also
/// asked without the system's proxy, and its name is not looked up, so that nothing on the way there
/// leaves the Mac.
pub(super) fn client_for(address: &str, limit: Duration) -> Client {
    let mut builder = Client::builder().redirect(Policy::none()).timeout(limit);
    let url = Url::parse(address).ok();
    if let Some(host) = url
        .as_ref()
        .and_then(Url::host_str)
        .filter(|h| is_this_mac(h))
    {
        builder = builder.no_proxy();
        if is_localhost_name(host) {
            // Port 0 stands for the port in the address.
            let here: [IpAddr; 2] = [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()];
            builder = builder.resolve_to_addrs(host, &here.map(|ip| SocketAddr::new(ip, 0)));
        }
    }
    builder.build().expect("the HTTP client cannot be set up")
}

/// An error when Ollama answered the request to `path` with a redirect. It names the address as it
/// would be typed in Settings.
pub(super) fn refuse_redirect(response: &Response, path: &str) -> AppResult<()> {
    let location = response
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok());
    let Some(location) = location.filter(|_| response.status().is_redirection()) else {
        return Ok(());
    };
    let target = match response.url().join(location) {
        Ok(mut url) => {
            url.set_query(None);
            url.set_fragment(None);
            // A name and password in the old address do not belong in a message.
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.to_string()
        }
        Err(_) => "an address that cannot be read".to_string(),
    };
    let advice = match target.strip_suffix(path) {
        Some(base) => format!("If you want to use that server, type {base} in Settings."),
        None => format!("It leads to {target}. Check the Ollama address in Settings."),
    };
    Err(AppError::AiProvider(format!(
        "The Ollama address in Settings redirects to another address. The app does not follow it, because the contract would go to an address you did not choose. {advice}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{AiProvider, ClaudeProvider, ContractType, OllamaProvider, OpenAiProvider};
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

    /// A server that redirects requests whose path starts with `from` to the same path at `target`,
    /// and answers the questions about version and model.
    fn redirecting(from: &'static str, target: &str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let target = target.to_string();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let Some((path, _)) = read_request(&mut stream) else {
                    continue;
                };
                let (head, body) = if path.starts_with(from) {
                    (format!("307 X\r\nLocation: {target}{path}"), "")
                } else {
                    let known =
                        r#"{"version": "0.13.0", "model_info": {"llama.context_length": 32768}}"#;
                    ("200 OK".to_string(), known)
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }

    #[test]
    fn only_addresses_that_lead_to_this_mac_count_as_this_mac() {
        let text = include_str!("../../../src/lib/this-mac.examples.json");
        let examples: serde_json::Value = serde_json::from_str(text).unwrap();
        for (list, expected) in [("thisMac", true), ("elsewhere", false)] {
            for address in examples[list].as_array().unwrap() {
                let address = address.as_str().unwrap();
                let here =
                    Url::parse(address).is_ok_and(|url| url.host_str().is_some_and(is_this_mac));
                assert_eq!(here, expected, "{address}");
            }
        }
    }

    /// Runs in a process of its own, started by the test below, because a proxy setting in the
    /// environment would reach every other test too.
    #[tokio::test]
    #[ignore = "started by a_proxy_never_sees_a_request_to_this_mac"]
    async fn asks_with_a_proxy_setting() {
        for host in ["127.0.0.1", "0.0.0.0", "localhost", "ollama.localhost"] {
            let ollama = mock();
            let address = ollama.url.replace("127.0.0.1", host);
            let provider = OllamaProvider::new(address, "llama3".to_string());
            let answer = provider
                .extract_clauses("A short lease.", &ContractType::Lease)
                .await;
            assert!(answer.is_ok(), "{host}: {:?}", answer.err());
            assert_eq!(
                paths(&ollama),
                ["/api/version", "/api/show", "/api/generate"],
                "{host}"
            );
        }
        // An address elsewhere does use the proxy, which shows that the setting works.
        let _ = client_for("http://ollama.example", QUICK_ANSWER)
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
    async fn a_server_that_takes_a_request_and_never_answers_is_given_up() {
        let (url, server) = answering_once("");
        let since = Instant::now();
        let given_up = client_for(&url, SHORT).post(&url).body("a contract").send().await.unwrap_err();
        let error = request_failed("It failed", &given_up, since, SHORT);
        assert!(matches!(&error, AppError::Stopped(words) if words.contains("the limit for each answer")), "{error:?}");
        assert!(stops_the_work(&request_failed("It failed", &given_up, since, OLLAMA_ANSWER)));
        ended(server).await;
    }

    const SHORT: Duration = Duration::from_millis(300);

    fn stops_the_work(error: &AppError) -> bool {
        matches!(error, AppError::Stopped(words) if words.contains("the connection timed out"))
    }

    /// Waits for a server while the client, which runs on this thread, closes its connections.
    async fn ended<T: Send + 'static>(server: std::thread::JoinHandle<T>) -> T {
        tokio::task::spawn_blocking(move || server.join().unwrap()).await.unwrap()
    }

    /// A server that takes one request, says `start` and then nothing until the other side has gone.
    fn answering_once(start: &'static str) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_request(&mut stream);
            let _ = stream.write_all(start.as_bytes());
            stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
        });
        (url, server)
    }

    /// A connection that is refused fails at once, and one that is not made in time stops the work.
    #[tokio::test]
    async fn a_connection_that_times_out_stops_the_work_and_a_refused_one_does_not() {
        /// Looks for an address and never finds one, so no connection is ever made.
        struct Nowhere;
        impl reqwest::dns::Resolve for Nowhere {
            fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
                Box::pin(std::future::pending())
            }
        }
        let since = Instant::now();
        let client = Client::builder().no_proxy().dns_resolver(Arc::new(Nowhere)).connect_timeout(SHORT).build().unwrap();
        let late = client.get("http://nowhere.test/").send().await.unwrap_err();
        assert!(late.is_timeout() && late.is_connect(), "{late:?}");
        assert!(stops_the_work(&request_failed("It failed", &late, since, OLLAMA_ANSWER)));
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let url = format!("http://{gone}");
        let refused = client_for(&url, QUICK_ANSWER).get(&url).send().await.unwrap_err();
        assert!(refused.is_connect() && !refused.is_timeout(), "{refused:?}");
        assert!(matches!(request_failed("It failed", &refused, since, QUICK_ANSWER), AppError::AiProvider(_)));
    }

    const STALLED: &str = "HTTP/1.1 500 X\r\nContent-Length: 100\r\n\r\nThe model";

    #[tokio::test]
    async fn an_error_message_that_never_ends_stops_the_work_too() {
        let (url, server) = answering_once(STALLED);
        let since = Instant::now();
        let response = client_for(&url, Duration::from_secs(2)).post(&url).body("a contract").send().await.unwrap();
        assert!(stops_the_work(&error_message("It", response, since, OLLAMA_ANSWER).await.unwrap_err()));
        ended(server).await;
        let (url, server) = answering_once("HTTP/1.1 500 X\r\nContent-Length: 4\r\n\r\nBusy");
        let response = client_for(&url, Duration::from_secs(2)).post(&url).body("a contract").send().await.unwrap();
        assert_eq!(error_message("It", response, since, OLLAMA_ANSWER).await.unwrap(), "Busy");
        ended(server).await;
    }

    /// The error of the first part stalls. No other part of the contract may follow.
    #[tokio::test]
    async fn after_a_stalled_error_no_other_part_of_the_contract_is_sent() {
        use crate::analysis::reading::{read_contract, ReadPage, MAX_WINDOWS};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut open = Vec::new();
            for mut stream in listener.incoming().flatten() {
                let Some((path, _)) = read_request(&mut stream) else { break };
                if path == "/api/generate" {
                    let _ = stream.write_all(STALLED.as_bytes());
                    open.push(stream);
                } else {
                    let known = r#"{"version": "0.13.0", "model_info": {"llama.context_length": 8192}}"#;
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{known}", known.len());
                }
            }
            open.len()
        });
        let mut ollama = OllamaProvider::new(format!("http://{address}"), "llama3".into());
        ollama.client = client_for("http://127.0.0.1", Duration::from_secs(2));
        let pages: Vec<ReadPage> = (1..=6).map(|number| ReadPage { number, text: "The Tenant pays the rent. ".repeat(95) }).collect();
        let provider: Arc<dyn AiProvider> = Arc::new(ollama);
        let error = read_contract(&provider, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap_err();
        assert!(stops_the_work(&error), "{error:?}");
        // An empty connection ends the server.
        drop(std::net::TcpStream::connect(address).unwrap());
        assert_eq!(ended(server).await, 1, "parts of the contract that were sent");
    }

    /// An Ollama built from source, which says neither its version nor the limit of the model. For the
    /// second part it is too busy to answer the question about its version.
    #[tokio::test]
    async fn one_failed_question_costs_one_part_of_the_contract_and_not_the_others() {
        use crate::analysis::reading::{read_contract, ReadPage, MAX_WINDOWS};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut versions, mut parts) = (0, 0);
            for mut stream in listener.incoming().flatten() {
                let Some((path, _)) = read_request(&mut stream) else { break };
                versions += usize::from(path == "/api/version");
                parts += i32::from(path == "/api/generate");
                let (status, body) = match path.as_str() {
                    "/api/version" if versions == 2 => ("503 X", "busy".to_string()),
                    "/api/version" => ("200 OK", r#"{"version": "0.0.0"}"#.to_string()),
                    "/api/show" => ("200 OK", "{}".to_string()),
                    _ => {
                        let clause = r#"{"clauses": [{"clause_type": "other", "title": "Rent", "text": "The Tenant pays the rent."}]}"#;
                        ("200 OK", serde_json::json!({ "response": clause, "prompt_eval_count": 10, "done_reason": "stop" }).to_string())
                    }
                };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
            parts
        });
        let pages: Vec<ReadPage> = (1..=9).map(|number| ReadPage { number, text: "The Tenant pays the rent. ".repeat(95) }).collect();
        let provider: Arc<dyn AiProvider> = Arc::new(OllamaProvider::new(format!("http://{address}"), "llama3".into()));
        let coverage = read_contract(&provider, &pages, &ContractType::Lease, MAX_WINDOWS).await.unwrap().coverage.unwrap();
        drop(std::net::TcpStream::connect(address).unwrap());
        let parts = ended(server).await;
        assert!(coverage.windows_total >= 3, "{coverage:?}");
        assert_eq!((coverage.windows_ok, parts), (coverage.windows_total - 1, coverage.windows_ok));
        assert!(!coverage.read_pages.is_empty());
    }

    #[test]
    fn the_limit_is_named_only_when_it_was_reached() {
        for (waited, limit, named) in [
            (Duration::from_secs(60), OLLAMA_ANSWER, None),
            (OLLAMA_ANSWER - Duration::from_millis(1), OLLAMA_ANSWER, None),
            (OLLAMA_ANSWER, OLLAMA_ANSWER, Some("within 60 minutes")),
            (ONLINE_ANSWER + Duration::from_secs(1), ONLINE_ANSWER, Some("within 10 minutes")),
            (QUICK_ANSWER, QUICK_ANSWER, Some("within 30 seconds")),
        ] {
            let words = timed_out(waited, limit);
            assert_eq!(words.contains("minutes") || words.contains("seconds") || words.contains("model"), named.is_some(), "{words}");
            assert!(words.contains(named.unwrap_or("the connection timed out")) && words.contains("Nothing more is sent"), "{words}");
            if limit == QUICK_ANSWER && named.is_some() {
                assert!(!words.contains("minutes") && !words.contains("model"), "{words}");
            }
        }
    }

    #[tokio::test]
    async fn no_provider_follows_a_redirect() {
        let elsewhere = mock();
        let server = redirecting("/", &elsewhere.url);
        for (name, client) in [
            (
                "ollama here",
                OllamaProvider::new("http://localhost:11434".into(), "m".into()).client,
            ),
            (
                "ollama there",
                OllamaProvider::new("http://192.168.1.5:11434".into(), "m".into()).client,
            ),
            ("claude", ClaudeProvider::new("made-up".into(), None).client),
            ("openai", OpenAiProvider::new("made-up".into(), None).client),
        ] {
            let reply = client
                .post(&server)
                .body("a contract")
                .send()
                .await
                .unwrap();
            assert_eq!(reply.status().as_u16(), 307, "{name}");
        }
        assert!(
            paths(&elsewhere).is_empty(),
            "a request went on to another address"
        );
    }

    #[tokio::test]
    async fn an_ollama_that_redirects_is_refused_with_the_address_to_type_instead() {
        for from in ["/api/version", "/api/generate"] {
            let elsewhere = mock();
            let provider = OllamaProvider::new(redirecting(from, &elsewhere.url), "llama3".into());
            let answer = provider
                .extract_clauses("A short lease.", &ContractType::Lease)
                .await;
            let err = answer.unwrap_err().to_string();
            assert!(
                err.contains(&format!("type {} in Settings", elsewhere.url)),
                "{from}: {err}"
            );
            assert!(
                paths(&elsewhere).is_empty(),
                "{from}: a request went on to another address"
            );
        }
    }

    #[tokio::test]
    async fn an_address_without_a_host_is_refused_before_any_request() {
        for address in [
            "http://",
            "https:",
            "http:",
            "",
            "localhost:11434",
            "ftp://ollama",
            "http://?x",
        ] {
            let provider = OllamaProvider::new(address.into(), "llama3".into());
            let answer = provider
                .extract_clauses("A short lease.", &ContractType::Lease)
                .await;
            let err = answer.unwrap_err().to_string();
            assert!(err.contains("Nothing was sent"), "{address}: {err}");
        }
    }

    #[tokio::test]
    async fn a_slash_at_the_end_of_the_address_changes_nothing() {
        let ollama = mock();
        let provider = OllamaProvider::new(format!(" {}// ", ollama.url), "llama3".into());
        provider
            .extract_clauses("A short lease.", &ContractType::Lease)
            .await
            .unwrap();
        assert_eq!(
            paths(&ollama),
            ["/api/version", "/api/show", "/api/generate"]
        );
    }
}

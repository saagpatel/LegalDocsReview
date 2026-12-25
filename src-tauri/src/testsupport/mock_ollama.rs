//! A mock Ollama server on a local port, for tests. It behaves like the real one where it
//! matters here: `/api/show` reports a context length, and `/api/generate` with `truncate: false`
//! refuses a prompt that does not fit `num_ctx` (counted at 4 bytes a token, as real English does).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

pub type Handler = Arc<dyn Fn(&str) -> String + Send + Sync>;

pub struct MockOllama {
    pub url: String,
    pub requests: Arc<Mutex<Vec<(String, Value)>>>,
    stop: Arc<AtomicBool>,
    addr: String,
}

impl MockOllama {
    /// `context_length` of `None` makes `/api/show` report nothing. `handler` gets the prompt
    /// (system and user text joined) and returns the model's reply text.
    pub fn start(context_length: Option<usize>, handler: Handler) -> Self {
        Self::start_with_version(context_length, "0.13.0", handler)
    }

    /// Like `start`, with the version `/api/version` reports.
    pub fn start_with_version(context_length: Option<usize>, version: &str, handler: Handler) -> Self {
        Self::start_full(context_length, version, 1.0, handler)
    }

    /// Like `start_with_version`, with the tokens the server counts for a prompt scaled by
    /// `count_factor` (1.0 counts 4 bytes a token; text of digits counts more).
    pub fn start_full(context_length: Option<usize>, version: &str, count_factor: f64, handler: Handler) -> Self {
        let version = version.to_string();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let requests: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (reqs, stop2) = (requests.clone(), stop.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = conn else { continue };
                let (reqs, handler, version) = (reqs.clone(), handler.clone(), version.clone());
                std::thread::spawn(move || serve(stream, context_length, version, count_factor, reqs, handler));
            }
        });
        Self { url: format!("http://{addr}"), requests, stop, addr }
    }

    pub fn generate_requests(&self) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "/api/generate")
            .map(|(_, b)| b.clone())
            .collect()
    }
}

impl Drop for MockOllama {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.addr);
    }
}

pub fn read_request(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let path = head.split_whitespace().nth(1)?.to_string();
    let len = head
        .lines()
        .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
        .unwrap_or(0);
    while buf.len() < header_end + len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    Some((path, buf[header_end..].to_vec()))
}

fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let text = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(text.as_bytes());
}

fn serve(
    mut stream: TcpStream,
    context_length: Option<usize>,
    version: String,
    count_factor: f64,
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    handler: Handler,
) {
    let Some((path, body)) = read_request(&mut stream) else { return };
    let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    requests.lock().unwrap().push((path.clone(), value.clone()));
    match path.as_str() {
        // A version of "none" stands for a server that does not answer /api/version.
        "/api/version" if version == "none" => respond(&mut stream, 404, "{}"),
        "/api/version" => respond(&mut stream, 200, &json!({ "version": version }).to_string()),
        "/api/show" => {
            let info = match context_length {
                Some(n) => json!({ "llama.context_length": n, "general.architecture": "llama" }),
                None => json!({}),
            };
            respond(&mut stream, 200, &json!({ "model_info": info }).to_string());
        }
        "/api/generate" => {
            let prompt = format!(
                "{}\n{}",
                value["system"].as_str().unwrap_or(""),
                value["prompt"].as_str().unwrap_or("")
            );
            let tokens = ((prompt.len() / 4) as f64 * count_factor) as usize;
            let num_ctx = value["options"]["num_ctx"].as_u64().unwrap_or(2048) as usize;
            if count_factor < 0.0 {
                // A negative factor stands for a 400 that has nothing to do with the context.
                respond(&mut stream, 400, &json!({ "error": "the model is busy" }).to_string());
                return;
            }
            let truncate = value["truncate"].as_bool().unwrap_or(true);
            if !truncate && tokens + 1 > num_ctx {
                respond(&mut stream, 400, &json!({ "error": "input length exceeds the context length" }).to_string());
                return;
            }
            let reply = handler(&prompt);
            // A reply that starts with CUT: stands for one the model cut at its length limit.
            let (reply, reason) = match reply.strip_prefix("CUT:") {
                Some(rest) => (rest.to_string(), "length"),
                None => (reply, "stop"),
            };
            respond(
                &mut stream,
                200,
                &if count_factor == 0.0 {
                    // A factor of 0 stands for a server that reports no prompt count.
                    json!({ "response": reply, "done_reason": reason })
                } else {
                    json!({ "response": reply, "prompt_eval_count": tokens, "done_reason": reason })
                }
                .to_string(),
            );
        }
        _ => respond(&mut stream, 404, "{}"),
    }
}

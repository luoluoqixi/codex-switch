use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::{BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

const IO_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HTTP_BODY_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CdpEndpoint {
    pub(crate) port: u16,
    pub(crate) browser_ws_url: String,
    pub(crate) browser: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageTarget {
    pub(crate) id: String,
    pub(crate) target_type: String,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) ws_url: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct CdpEvent {
    pub(crate) method: String,
    pub(crate) params: Value,
}

/// Probe verified loopback ports for a responsive CDP `/json/version` endpoint.
pub(crate) fn discover_endpoint(
    preferred_ports: &[u16],
    candidate_ports: &[u16],
    verify_port: impl Fn(u16) -> Result<()>,
) -> Result<Option<CdpEndpoint>> {
    let mut ports = Vec::new();
    for port in preferred_ports.iter().chain(candidate_ports.iter()) {
        if candidate_ports.contains(port) && !ports.contains(port) {
            ports.push(*port);
        }
    }
    let mut failure = None;
    for port in ports {
        let probe = (|| -> Result<CdpEndpoint> {
            verify_port(port)?;
            let version = get_json(port, "/json/version")?;
            // Recheck ownership after HTTP discovery before accepting the URL.
            verify_port(port)?;
            let ws_url = version["webSocketDebuggerUrl"]
                .as_str()
                .context("CDP /json/version missing webSocketDebuggerUrl")?;
            ensure!(
                valid_ws_url(ws_url, port, "browser"),
                "Invalid CDP browser WebSocket address"
            );
            Ok(CdpEndpoint {
                port,
                browser_ws_url: ws_url.to_owned(),
                browser: version["Browser"].as_str().unwrap_or_default().to_owned(),
            })
        })();
        match probe {
            Ok(endpoint) => return Ok(Some(endpoint)),
            Err(error) if is_transient_io(&error) => {}
            Err(error) => failure = Some(error),
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

/// Fetch inspectable targets from a verified CDP debugging port.
pub(crate) fn list_targets(
    port: u16,
    verify_port: impl Fn(u16) -> Result<()>,
) -> Result<Vec<PageTarget>> {
    verify_port(port)?;
    let raw = get_json(port, "/json/list")?;
    verify_port(port)?;
    let list = raw
        .as_array()
        .context("CDP /json/list did not return a JSON array")?;
    let mut targets = Vec::new();
    for item in list {
        let id = item["id"].as_str().unwrap_or_default();
        let Some(ws_url) = item["webSocketDebuggerUrl"].as_str() else {
            continue;
        };
        if id.is_empty()
            || !valid_ws_url(ws_url, port, "page")
            || !ws_url.ends_with(&format!("/devtools/page/{id}"))
        {
            continue;
        }
        targets.push(PageTarget {
            id: id.to_owned(),
            target_type: item["type"].as_str().unwrap_or_default().to_owned(),
            title: item["title"].as_str().unwrap_or_default().to_owned(),
            url: item["url"].as_str().unwrap_or_default().to_owned(),
            ws_url: ws_url.to_owned(),
        });
    }
    Ok(targets)
}

#[allow(dead_code)]
pub(crate) struct CdpConnection {
    port: u16,
    socket: WebSocket<TcpStream>,
    next_id: u64,
    pending_events: VecDeque<CdpEvent>,
}

#[allow(dead_code)]
impl CdpConnection {
    pub(crate) fn connect(
        ws_url: &str,
        port: u16,
        kind: &str,
        verify_port: impl Fn(u16) -> Result<()>,
    ) -> Result<Self> {
        ensure!(
            valid_ws_url(ws_url, port, kind),
            "Refusing to connect to invalid CDP WebSocket address"
        );
        verify_port(port)?;
        let stream = connect_loopback(port)?;
        let (socket, _) =
            tungstenite::client(ws_url, stream).context("Could not connect to CDP WebSocket")?;
        Ok(Self {
            port,
            socket,
            next_id: 0,
            pending_events: VecDeque::new(),
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.call_with_timeout(method, params, DEFAULT_COMMAND_TIMEOUT)
    }

    pub(crate) fn call_with_timeout(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.socket.send(Message::Text(
            json!({"id": id, "method": method, "params": params})
                .to_string()
                .into(),
        ))?;
        let deadline = Instant::now() + timeout;
        loop {
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for CDP response to {method}"
            );
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            self.socket.get_mut().set_read_timeout(Some(remaining))?;
            let message = self
                .socket
                .read()
                .with_context(|| format!("Could not read CDP response for {method}"))?;
            match message {
                Message::Text(text) => {
                    let response: Value = serde_json::from_str(&text)?;
                    if let Some(event_method) = response["method"].as_str() {
                        self.pending_events.push_back(CdpEvent {
                            method: event_method.to_owned(),
                            params: response["params"].clone(),
                        });
                        continue;
                    }
                    if response["id"].as_u64() != Some(id) {
                        continue;
                    }
                    if let Some(error) = response.get("error") {
                        bail!(
                            "CDP request {method} failed: {}",
                            error["message"].as_str().unwrap_or("unknown error")
                        );
                    }
                    return Ok(response["result"].clone());
                }
                Message::Close(_) => bail!("CDP connection closed while waiting for {method}"),
                _ => {}
            }
        }
    }

    pub(crate) fn evaluate(&mut self, expression: &str) -> Result<Value> {
        self.evaluate_with_timeout(expression, DEFAULT_COMMAND_TIMEOUT)
    }

    pub(crate) fn evaluate_with_timeout(
        &mut self,
        expression: &str,
        timeout: Duration,
    ) -> Result<Value> {
        let result = self.call_with_timeout(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": false,
            }),
            timeout,
        )?;
        if let Some(exception) = result.get("exceptionDetails") {
            let text = exception["exception"]["description"]
                .as_str()
                .or_else(|| exception["text"].as_str())
                .unwrap_or("JavaScript evaluation failed");
            bail!("CDP evaluation error: {text}");
        }
        Ok(result["result"]["value"].clone())
    }

    pub(crate) fn drain_events(&mut self, wait: Duration) -> Result<Vec<CdpEvent>> {
        let mut events: Vec<_> = self.pending_events.drain(..).collect();
        if wait.is_zero() {
            return Ok(events);
        }
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            self.socket.get_mut().set_read_timeout(Some(remaining))?;
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    let message: Value = serde_json::from_str(&text)?;
                    if let Some(method) = message["method"].as_str() {
                        events.push(CdpEvent {
                            method: method.to_owned(),
                            params: message["params"].clone(),
                        });
                    }
                }
                Ok(Message::Close(_)) => bail!("CDP target closed WebSocket connection"),
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    break;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(events)
    }
}

pub(crate) fn valid_ws_url(url: &str, port: u16, kind: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "ws"
        && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
        && parsed.port() == Some(port)
        && parsed.path().starts_with(&format!("/devtools/{kind}/"))
        && parsed.query().is_none()
        && parsed.fragment().is_none()
}

fn connect_loopback(port: u16) -> Result<TcpStream> {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    Ok(stream)
}

fn get_json(port: u16, path: &str) -> Result<Value> {
    let mut stream = connect_loopback(port)?;
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes())?;
    stream.flush()?;
    read_http_json(stream, path)
}

fn read_http_json(stream: impl Read, path: &str) -> Result<Value> {
    let mut reader = BufReader::new(stream);
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        ensure!(
            header.len() < 64 * 1024,
            "CDP HTTP {path} response headers are too long"
        );
        let mut byte = [0u8; 1];
        reader
            .read_exact(&mut byte)
            .with_context(|| format!("Incomplete HTTP response headers from CDP {path}"))?;
        header.push(byte[0]);
    }
    let header =
        std::str::from_utf8(&header).context("Invalid UTF-8 in CDP HTTP response headers")?;
    let status = header
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default();
    ensure!(status == "200", "CDP HTTP {path} returned status {status}");
    let content_length = header
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .find_map(|(key, value)| {
            key.trim()
                .eq_ignore_ascii_case("Content-Length")
                .then_some(value.trim())
        });
    let body = if let Some(raw_len) = content_length {
        let length = raw_len
            .parse::<usize>()
            .context("Invalid Content-Length from CDP endpoint")?;
        ensure!(
            length as u64 <= MAX_HTTP_BODY_BYTES,
            "CDP HTTP {path} response body is too large"
        );
        // Chromium keeps DevTools HTTP sockets alive even with `Connection: close`.
        // Read the exact framed body instead of waiting for an EOF that may never arrive.
        let mut body = vec![0u8; length];
        reader
            .read_exact(&mut body)
            .with_context(|| format!("Incomplete HTTP response body from CDP {path}"))?;
        body
    } else {
        let mut body = Vec::new();
        reader.take(MAX_HTTP_BODY_BYTES).read_to_end(&mut body)?;
        body
    };
    serde_json::from_slice(&body).context("Invalid JSON from CDP endpoint")
}

fn is_transient_io(error: &anyhow::Error) -> bool {
    error.downcast_ref::<std::io::Error>().is_some_and(|error| {
        matches!(
            error.kind(),
            std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::WouldBlock
                | std::io::ErrorKind::ConnectionReset
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};

    #[test]
    fn valid_ws_url_enforces_loopback_port_and_devtools_path() {
        assert!(valid_ws_url(
            "ws://127.0.0.1:9349/devtools/browser/abc",
            9349,
            "browser"
        ));
        assert!(valid_ws_url(
            "ws://localhost:9349/devtools/page/123",
            9349,
            "page"
        ));
        assert!(!valid_ws_url(
            "ws://127.0.0.1:9348/devtools/browser/abc",
            9349,
            "browser"
        ));
        assert!(!valid_ws_url(
            "ws://192.168.1.2:9349/devtools/browser/abc",
            9349,
            "browser"
        ));
        assert!(!valid_ws_url(
            "wss://127.0.0.1:9349/devtools/browser/abc",
            9349,
            "browser"
        ));
        assert!(!valid_ws_url(
            "ws://127.0.0.1:9349/devtools/page/abc",
            9349,
            "browser"
        ));
        assert!(!valid_ws_url(
            "ws://127.0.0.1:9349/devtools/browser/abc?token=1",
            9349,
            "browser"
        ));
    }

    #[test]
    fn discover_endpoint_and_list_targets_work_against_loopback_http_mock() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            // Keep accepted sockets alive until the client finishes reading to
            // emulate Chromium's DevTools HTTP keep-alive behavior.
            let mut open_streams = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut raw = Vec::new();
                while !raw.ends_with(b"\r\n\r\n") {
                    let mut byte = [0u8; 1];
                    stream.read_exact(&mut byte).unwrap();
                    raw.push(byte[0]);
                }
                let req = String::from_utf8_lossy(&raw);
                let body = if req.starts_with("GET /json/version ") {
                    json!({
                        "Browser": "Antigravity/2.37.0",
                        "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/browser/mock")
                    })
                    .to_string()
                } else {
                    json!([
                        {
                            "id": "p1",
                            "type": "page",
                            "title": "Antigravity",
                            "url": "https://antigravity.local/",
                            "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/page/p1")
                        },
                        {
                            "id": "bad",
                            "type": "page",
                            "title": "Bad",
                            "url": "https://evil.invalid/",
                            "webSocketDebuggerUrl": "ws://127.0.0.1:1/devtools/page/bad"
                        }
                    ])
                    .to_string()
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
                stream.flush().unwrap();
                open_streams.push(stream);
            }
            open_streams
        });

        let endpoint = discover_endpoint(&[port], &[port], |_| Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(endpoint.port, port);
        assert_eq!(endpoint.browser, "Antigravity/2.37.0");

        let targets = list_targets(port, |_| Ok(())).unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id, "p1");
        assert_eq!(targets[0].title, "Antigravity");

        let _keep_alive = server.join().unwrap();
    }

    #[test]
    fn cdp_connection_buffers_events_and_evaluates_values() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let Message::Text(req) = ws.read().unwrap() else {
                panic!("Expected JSON-RPC request");
            };
            let req: Value = serde_json::from_str(&req).unwrap();
            // Send an unsolicited event before the reply to verify event buffering.
            ws.send(Message::Text(
                json!({"method": "Runtime.executionContextsCleared", "params": {}})
                    .to_string()
                    .into(),
            ))
            .unwrap();
            ws.send(Message::Text(
                json!({
                    "id": req["id"],
                    "result": { "result": { "type": "string", "value": "ok" } }
                })
                .to_string()
                .into(),
            ))
            .unwrap();
        });

        let ws_url = format!("ws://127.0.0.1:{port}/devtools/page/p1");
        let mut conn = CdpConnection::connect(&ws_url, port, "page", |_| Ok(())).unwrap();
        assert_eq!(conn.evaluate("'ok'").unwrap(), json!("ok"));
        let events = conn.drain_events(Duration::ZERO).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].method, "Runtime.executionContextsCleared");

        server.join().unwrap();
    }
}

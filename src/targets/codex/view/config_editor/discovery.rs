use super::draft::Draft;
use anyhow::{Context, Result, ensure};
use reqwest::{
    Url,
    blocking::Client,
    header::{HeaderName, HeaderValue},
    redirect::Policy,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::Read,
    time::{Duration, Instant},
};

#[derive(PartialEq, Eq)]
pub(super) struct Request {
    url: Url,
    gemini: bool,
    token: String,
    headers: Vec<(String, String)>,
}

fn is_local(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "[::1]"))
}

fn address(input: &str) -> Result<Url> {
    let url = Url::parse(input).ok().context(crate::tr!("visual.url"))?;
    let local = is_local(&url);
    ensure!(
        url.host().is_some()
            && (url.scheme() == "https" || (local && url.scheme() == "http"))
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        crate::tr!("visual.url")
    );
    Ok(url)
}

impl Request {
    pub fn new(doc: &Draft, provider: &str) -> Result<Self> {
        let (prefix, base, catalog, token, header, gemini) = match doc {
            Draft::Gateway(_) => {
                let protocol = doc.get(&["gateway", "wireProtocol"]);
                ensure!(
                    matches!(protocol.as_str(), "" | "genai" | "openai"),
                    crate::tr!("visual.shape")
                );
                (
                    vec!["gateway"],
                    "url",
                    "",
                    "apiKey",
                    "customHeaders",
                    protocol != "openai",
                )
            }
            Draft::Codex(_) => (
                vec!["model_providers", provider],
                "base_url",
                "model_catalog_url",
                "experimental_bearer_token",
                "http_headers",
                false,
            ),
        };
        let field = |name| doc.get(&[prefix.as_slice(), &[name]].concat());
        let mut url = address(&field(base))?;
        let specific = if catalog.is_empty() {
            String::new()
        } else {
            field(catalog)
        };
        if !specific.is_empty() {
            let target = address(&specific)?;
            ensure!(target.origin() == url.origin(), crate::tr!("visual.origin"));
            url = target;
        } else {
            let path = url.path().trim_end_matches('/');
            let version = if gemini { "/v1beta" } else { "/v1" };
            let version = if matches!(doc, Draft::Codex(_)) || path.ends_with(version) {
                ""
            } else {
                version
            };
            url.set_path(&format!("{path}{version}/models"));
        }
        if gemini {
            url.query_pairs_mut().append_pair("pageSize", "1000");
        }
        let mut keys = prefix.clone();
        keys.push(header);
        let headers = doc
            .keys(&keys)
            .into_iter()
            .map(|name| {
                let value = doc.get(&[keys.as_slice(), &[&name]].concat());
                (name, value)
            })
            .collect();
        Ok(Self {
            url,
            token: field(token),
            headers,
            gemini,
        })
    }

    pub fn fetch(&self) -> Result<Vec<String>> {
        let network = crate::tr!("visual.network");
        let invalid = crate::tr!("visual.response");
        let builder = Client::builder().redirect(Policy::none());
        // Loopback requests, including local tests, should never go through a system proxy.
        let builder = if is_local(&self.url) {
            builder.no_proxy()
        } else {
            builder
        };
        let client = builder.build().ok().context(network)?;
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        let mut tokens = HashSet::new();
        let mut url = self.url.clone();
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .context(network)?;
            let mut request = client.get(url).timeout(remaining);
            for (key, val) in &self.headers {
                let key = HeaderName::from_bytes(key.as_bytes())
                    .ok()
                    .context(crate::tr!("visual.header_error"))?;
                ensure!(
                    !matches!(
                        key.as_str(),
                        "host"
                            | "content-length"
                            | "transfer-encoding"
                            | "connection"
                            | "proxy-authorization"
                    ),
                    crate::tr!("visual.header_error")
                );
                let mut val = HeaderValue::from_str(val)
                    .ok()
                    .context(crate::tr!("visual.header_error"))?;
                val.set_sensitive(true);
                request = request.header(key, val);
            }
            if !self.token.is_empty()
                && !self
                    .headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            {
                request = request.bearer_auth(&self.token);
            }
            let response = request.send().ok().context(network)?;
            ensure!(
                response.status().is_success(),
                crate::tr!("visual.http";status=response.status().as_u16())
            );
            let data: Value = serde_json::from_reader(response.take(8 * 1024 * 1024))
                .ok()
                .context(invalid)?;
            let (list, key) = if self.gemini {
                ("models", "name")
            } else {
                ("data", "id")
            };
            for model in data[list].as_array().context(invalid)? {
                if let Some(id) = model[key].as_str() {
                    let id = if self.gemini {
                        id.strip_prefix("models/").unwrap_or(id)
                    } else {
                        id
                    };
                    if !id.is_empty()
                        && !id.chars().any(char::is_control)
                        && seen.insert(id.to_owned())
                    {
                        ids.push(id.to_owned());
                    }
                }
            }
            let Some(next) = data["nextPageToken"]
                .as_str()
                .filter(|s| self.gemini && !s.is_empty())
            else {
                break;
            };
            ensure!(tokens.len() < 50 && tokens.insert(next.to_owned()), invalid);
            url = self.url.clone();
            url.query_pairs_mut().append_pair("pageToken", next);
        }
        ensure!(!ids.is_empty(), invalid);
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn gateway_paginates_with_bearer_and_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for i in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let lines = BufReader::new(&mut stream)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|l| !l.is_empty())
                    .collect::<Vec<_>>();
                assert!(lines[0].starts_with("GET /v1beta/models?pageSize=1000"));
                assert_eq!(lines[0].contains("pageToken=next"), i == 1);
                assert!(
                    lines
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case("authorization: Bearer fixture"))
                );
                assert!(lines.iter().any(|l| l.eq_ignore_ascii_case("x-test: a")));
                let body = if i == 0 {
                    r#"{"models":[{"name":"models/a"}],"nextPageToken":"next"}"#
                } else {
                    r#"{"models":[{"name":"models/a"},{"name":"models/b"}]}"#
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let doc = Draft::Gateway(
            json!({"gateway":{"url":url,"apiKey":"fixture","customHeaders":{"X-Test":"a"}}}),
        );
        assert_eq!(Request::new(&doc, "").unwrap().fetch().unwrap(), ["a", "b"]);
        server.join().unwrap();
    }
    #[test]
    fn openai_models_and_errors_use_only_the_expected_endpoint() {
        for (status, body) in [
            (
                "200 OK",
                r#"{"data":[{"id":"test-a"},{"id":"test-b"},{"id":"test-a"}]}"#,
            ),
            ("302 Found", "sensitive response"),
            ("401 Unauthorized", "sensitive response"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let lines = BufReader::new(&mut stream)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|l| !l.is_empty())
                    .collect::<Vec<_>>();
                assert_eq!(lines[0], "GET /v1/models HTTP/1.1");
                assert!(
                    lines
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case("authorization: Bearer private-fixture"))
                );
                write!(stream,"HTTP/1.1 {status}\r\nLocation: /other\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            });
            let doc=Draft::parse(&format!("[model_providers.demo]\nbase_url='{url}/v1'\nexperimental_bearer_token='private-fixture'"),false).unwrap();
            let result = Request::new(&doc, "demo").unwrap().fetch();
            server.join().unwrap();
            if status.starts_with("200") {
                assert_eq!(result.unwrap(), ["test-a", "test-b"]);
            } else {
                let msg = result.unwrap_err().to_string();
                assert!(msg.contains(&status[..3]));
                assert!(!msg.contains("private-fixture") && !msg.contains("sensitive response"));
            }
        }
    }

    #[test]
    fn catalog_paths_and_origin_checks() {
        let mut doc = Draft::parse(
            "[model_providers.test]\nbase_url='https://example.org/v1/'",
            false,
        )
        .unwrap();
        assert_eq!(
            Request::new(&doc, "test").unwrap().url.as_str(),
            "https://example.org/v1/models"
        );
        let path = ["model_providers", "test", "model_catalog_url"];
        doc.put(&path, "https://example.org/catalog", false)
            .unwrap();
        assert_eq!(Request::new(&doc, "test").unwrap().url.path(), "/catalog");
        doc.put(&path, "https://other.example/catalog", false)
            .unwrap();
        assert!(Request::new(&doc, "test").is_err());
        let doc = Draft::Gateway(
            json!({"gateway":{"url":"https://example.org","wireProtocol":"openai"}}),
        );
        assert_eq!(Request::new(&doc, "").unwrap().url.path(), "/v1/models");
        assert!(address("http://example.org").is_err());
        assert!(address("https://user:pw@example.org").is_err());
    }
}

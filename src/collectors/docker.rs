//! Local Docker Engine inventory over HTTP/1.0 on a Unix socket.
//!
//! Only `Id`, `Names`, `State`, `Ports` and four Compose labels survive
//! deserialisation; `Command`, `Mounts` and all other labels are discarded
//! while parsing, and container inspect (which returns env) is never called.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::{IgnoredAny, MapAccess, Visitor};

use crate::model::{ComposeLabels, Container, PathObs, Published};

pub const MAX_API: (u32, u32) = (1, 54);
pub const MIN_API: (u32, u32) = (1, 41);
pub const HEADER_CAP: usize = 16 << 10;
pub const BODY_CAP: usize = 8 << 20;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EndpointError {
    #[error("Docker context is not a local Unix socket")]
    Remote,
    #[error("unexpected Docker context output")]
    Malformed,
}

/// Parse `docker context inspect --format '{{json .Endpoints.docker.Host}}'`.
pub fn parse_endpoint(stdout: &[u8]) -> Result<PathBuf, EndpointError> {
    let host: String = serde_json::from_slice(stdout).map_err(|_| EndpointError::Malformed)?;
    let path = host.strip_prefix("unix://").ok_or(EndpointError::Remote)?;
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err(EndpointError::Malformed);
    }
    Ok(path.to_path_buf())
}

/// Upper bound on the other local contexts probed for a running engine.
pub const MAX_CONTEXTS: usize = 16;

/// A Docker context whose endpoint is a local Unix socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalContext {
    pub name: String,
    pub socket: PathBuf,
}

#[derive(Deserialize)]
struct RawContext {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "DockerEndpoint", default)]
    endpoint: String,
    #[serde(rename = "Error", default)]
    error: String,
}

/// Parse `docker context ls --format '{{json .}}'` (one JSON object per
/// line). Keeps healthy contexts with a `unix://<absolute>` endpoint; remote,
/// broken and malformed entries are skipped. Order is preserved and the
/// result holds at most [`MAX_CONTEXTS`] entries.
pub fn parse_contexts(stdout: &[u8]) -> Vec<LocalContext> {
    stdout
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<RawContext>(line).ok())
        .filter(|c| c.error.is_empty())
        .filter_map(|c| {
            let path = Path::new(c.endpoint.strip_prefix("unix://")?);
            path.is_absolute().then(|| LocalContext {
                name: c.name,
                socket: path.to_path_buf(),
            })
        })
        .take(MAX_CONTEXTS)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HttpError {
    #[error("malformed HTTP response")]
    Malformed,
    #[error("HTTP status {0}")]
    Status(u16),
    #[error("HTTP response too large")]
    TooLarge,
}

/// Split an EOF-delimited HTTP/1.0 response into headers and body.
/// Lower-cased header names with trimmed values.
pub type Headers = Vec<(String, String)>;

pub fn parse_response(raw: &[u8]) -> Result<(Headers, &[u8]), HttpError> {
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or(HttpError::Malformed)?;
    if end > HEADER_CAP {
        return Err(HttpError::TooLarge);
    }
    let head = std::str::from_utf8(&raw[..end]).map_err(|_| HttpError::Malformed)?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or(HttpError::Malformed)?;
    let mut parts = status_line.split(' ');
    let proto = parts.next().unwrap_or("");
    if !proto.starts_with("HTTP/1.") {
        return Err(HttpError::Malformed);
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or(HttpError::Malformed)?;
    if status != 200 {
        return Err(HttpError::Status(status));
    }
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Ok((headers, &raw[end + 4..]))
}

/// Choose the API version: `min(server, MAX_API)`, rejecting servers older
/// than `MIN_API`.
pub fn negotiate(headers: &[(String, String)]) -> Option<String> {
    let server = headers
        .iter()
        .find(|(k, _)| k == "api-version")
        .map(|(_, v)| v.as_str())?;
    let (maj, min) = server.split_once('.')?;
    let version = (maj.parse::<u32>().ok()?, min.parse::<u32>().ok()?);
    if version < MIN_API {
        return None;
    }
    let (maj, min) = version.min(MAX_API);
    Some(format!("v{maj}.{min}"))
}

#[derive(Deserialize)]
struct RawContainer {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Names", default)]
    names: Vec<String>,
    #[serde(rename = "State", default)]
    state: String,
    #[serde(rename = "Ports", default)]
    ports: Option<Vec<RawPort>>,
    #[serde(rename = "Labels", default)]
    labels: Option<Labels>,
}

#[derive(Deserialize)]
struct RawPort {
    #[serde(rename = "IP", default)]
    ip: Option<String>,
    #[serde(rename = "PublicPort", default)]
    public_port: Option<u16>,
    #[serde(rename = "Type", default)]
    kind: String,
}

/// Compose labels only; every other label is skipped without allocation.
#[derive(Default)]
struct Labels(BTreeMap<&'static str, String>);

const KEPT_LABELS: [&str; 4] = [
    "com.docker.compose.project",
    "com.docker.compose.service",
    "com.docker.compose.project.working_dir",
    "com.docker.compose.oneoff",
];

impl<'de> Deserialize<'de> for Labels {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Labels;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a label map")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Labels, A::Error> {
                let mut out = BTreeMap::new();
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match KEPT_LABELS.iter().find(|k| **k == key) {
                        Some(k) => {
                            out.insert(*k, map.next_value::<String>()?);
                        }
                        None => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(Labels(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// Parse `GET /containers/json?all=1`. `classify` turns a Compose working
/// directory into a [`PathObs`] (filesystem access is injected for tests).
pub fn parse_containers(
    body: &[u8],
    classify: &dyn Fn(&Path) -> PathObs,
) -> Result<Vec<Container>, serde_json::Error> {
    let raw: Vec<RawContainer> = serde_json::from_slice(body)?;
    let mut out: Vec<Container> = raw
        .into_iter()
        .map(|c| {
            let running = c.state == "running";
            let labels = c.labels.unwrap_or_default().0;
            let compose = labels
                .get("com.docker.compose.project")
                .map(|project| ComposeLabels {
                    project: project.clone(),
                    service: labels.get("com.docker.compose.service").cloned(),
                    working_dir: labels
                        .get("com.docker.compose.project.working_dir")
                        .map(Path::new)
                        .filter(|p| p.is_absolute())
                        .map(classify),
                });
            let mut published: Vec<Published> = if running {
                c.ports
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.kind == "tcp")
                    .filter_map(|p| {
                        let port = p.public_port.filter(|p| *p > 0)?;
                        let addr = match p.ip.as_deref() {
                            None | Some("") => None,
                            Some(ip) => ip.parse::<IpAddr>().ok().filter(|a| !a.is_unspecified()),
                        };
                        Some(Published { addr, port })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            published.sort_by_key(|p| (p.port, p.addr));
            published.dedup();
            let name = c
                .names
                .first()
                .map(|n| n.trim_start_matches('/').to_owned())
                .unwrap_or_else(|| c.id.chars().take(12).collect());
            Container {
                id: c.id,
                name,
                running,
                compose,
                published,
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        assert_eq!(
            parse_endpoint(b"\"unix:///Users/dev/.docker/run/docker.sock\"\n").unwrap(),
            PathBuf::from("/Users/dev/.docker/run/docker.sock")
        );
        assert_eq!(
            parse_endpoint(b"\"tcp://10.0.0.1:2375\""),
            Err(EndpointError::Remote)
        );
        assert_eq!(
            parse_endpoint(b"\"ssh://host\""),
            Err(EndpointError::Remote)
        );
        assert_eq!(
            parse_endpoint(b"\"npipe:////./pipe/docker\""),
            Err(EndpointError::Remote)
        );
        assert_eq!(
            parse_endpoint(b"\"unix://relative\""),
            Err(EndpointError::Malformed)
        );
        assert_eq!(parse_endpoint(b"garbage"), Err(EndpointError::Malformed));
    }

    /// Captured on a host running Docker Desktop, OrbStack and Colima.
    const CONTEXTS: &str = include_str!("../../tests/fixtures/engines/docker-context-ls.jsonl");

    #[test]
    fn local_contexts() {
        let cs = parse_contexts(CONTEXTS.as_bytes());
        let names: Vec<&str> = cs.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["colima", "default", "desktop-linux", "orbstack"]);
        assert_eq!(
            cs[0].socket,
            PathBuf::from("/Users/dev/Library/preferences/colima/default/docker.sock")
        );
        let mixed = format!(
            "{CONTEXTS}{}\n{}\nnot json\n{}\n",
            r#"{"Name":"remote","DockerEndpoint":"ssh://build-host","Error":""}"#,
            r#"{"Name":"broken","DockerEndpoint":"unix:///x.sock","Error":"meta.json: corrupt"}"#,
            r#"{"Name":"rel","DockerEndpoint":"unix://run/docker.sock","Error":""}"#,
        );
        assert_eq!(parse_contexts(mixed.as_bytes()).len(), 4);
        let many: String = (0..40)
            .map(|i| format!("{{\"Name\":\"c{i}\",\"DockerEndpoint\":\"unix:///s{i}\"}}\n"))
            .collect();
        assert_eq!(parse_contexts(many.as_bytes()).len(), MAX_CONTEXTS);
        assert!(parse_contexts(b"").is_empty());
    }

    #[test]
    fn http() {
        let raw = b"HTTP/1.0 200 OK\r\nApi-Version: 1.54\r\nContent-Type: text/plain\r\n\r\nOK";
        let (h, body) = parse_response(raw).unwrap();
        assert_eq!(body, b"OK");
        assert_eq!(negotiate(&h).as_deref(), Some("v1.54"));
        assert_eq!(
            parse_response(b"HTTP/1.0 500 Oops\r\n\r\n"),
            Err(HttpError::Status(500))
        );
        assert_eq!(
            parse_response(b"HTTP/1.0 200 OK\r\n"),
            Err(HttpError::Malformed)
        );
        assert_eq!(
            parse_response(b"SSH-2.0\r\n\r\n"),
            Err(HttpError::Malformed)
        );
        let v = |s: &str| negotiate(&[("api-version".into(), s.into())]);
        assert_eq!(v("1.99").as_deref(), Some("v1.54"));
        assert_eq!(v("1.41").as_deref(), Some("v1.41"));
        assert_eq!(v("1.40"), None);
        assert_eq!(v("x"), None);
    }

    const LIST: &str = r#"[
      {"Id":"aaa","Names":["/app-auth-web-1"],"Command":"secret --token=CANARY_DOCKER","State":"running",
       "Ports":[{"IP":"127.0.0.1","PrivatePort":80,"PublicPort":47101,"Type":"tcp"},
                {"IP":"0.0.0.0","PrivatePort":81,"PublicPort":47102,"Type":"tcp"},
                {"IP":"::","PrivatePort":81,"PublicPort":47102,"Type":"tcp"},
                {"PrivatePort":9,"Type":"udp"}],
       "Labels":{"com.docker.compose.project":"app-auth","com.docker.compose.service":"web",
                 "com.docker.compose.project.working_dir":"/w/app.auth",
                 "com.docker.compose.project.config_files":"/w/a.yml,/w/b.yml","token":"CANARY_LABEL"},
       "Mounts":[{"Source":"/x"}]},
      {"Id":"bbb","Names":["/plain-db"],"State":"exited","Ports":[{"IP":"0.0.0.0","PublicPort":5432,"Type":"tcp"}],"Labels":null},
      {"Id":"ccc","Names":[],"State":"running","Ports":null}
    ]"#;

    #[test]
    fn containers_are_minimised() {
        let cs = parse_containers(LIST.as_bytes(), &|p| PathObs::Live(p.to_path_buf())).unwrap();
        assert_eq!(cs.len(), 3);
        let web = cs.iter().find(|c| c.name == "app-auth-web-1").unwrap();
        assert!(web.running);
        assert_eq!(
            web.published,
            vec![
                Published {
                    addr: Some("127.0.0.1".parse().unwrap()),
                    port: 47101
                },
                Published {
                    addr: None,
                    port: 47102
                },
            ]
        );
        let compose = web.compose.as_ref().unwrap();
        assert_eq!(compose.project, "app-auth");
        assert_eq!(
            compose.working_dir,
            Some(PathObs::Live("/w/app.auth".into()))
        );
        let dbg = format!("{cs:?}");
        assert!(!dbg.contains("CANARY"), "{dbg}");
        let plain = cs.iter().find(|c| c.name == "plain-db").unwrap();
        assert!(!plain.running && plain.published.is_empty() && plain.compose.is_none());
        assert!(cs.iter().any(|c| c.name == "ccc"));
    }

    #[test]
    fn truncated_body_is_an_error() {
        assert!(parse_containers(&LIST.as_bytes()[..200], &|p| PathObs::Live(p.into())).is_err());
    }
}

//! Reduce a PostgreSQL URL to a local target without retaining credentials.
//!
//! Supports the libpq URI subset used by local development. Anything that
//! drivers interpret differently is unverified rather than guessed (review
//! M1). The input is only borrowed; errors never contain input text.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::model::{DbTarget, Unverifiable};

/// libpq query parameters that override the URI's target (architecture D9).
const OVERRIDES: &[&str] = &["host", "hostaddr", "port", "dbname", "service"];

pub fn parse(url: &str) -> Result<DbTarget, Unverifiable> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or(Unverifiable::UnsupportedScheme)?;
    if !scheme.eq_ignore_ascii_case("postgres") && !scheme.eq_ignore_ascii_case("postgresql") {
        return Err(Unverifiable::UnsupportedScheme);
    }
    if rest.contains('#') {
        return Err(Unverifiable::Fragment);
    }
    let auth_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(auth_end);
    let hostport = match authority.matches('@').count() {
        0 => authority,
        1 => authority.split_once('@').map(|(_, h)| h).unwrap_or(""),
        _ => return Err(Unverifiable::AmbiguousUserinfo),
    };
    if hostport.contains(',') {
        return Err(Unverifiable::MultiHost);
    }
    if hostport.contains('%') {
        return Err(Unverifiable::EncodedHost);
    }
    let (host, port) = split_host_port(hostport)?;
    if host.is_empty() {
        return Err(Unverifiable::SocketHost);
    }
    if !is_loopback(host) {
        return Err(Unverifiable::NonLoopbackHost);
    }
    let port = match port {
        None => 5432,
        Some(p) => parse_port(p).ok_or(Unverifiable::InvalidPort)?,
    };

    let (path, query) = match tail.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (tail, None),
    };
    if let Some(query) = query {
        for param in query.split('&') {
            let key = param.split_once('=').map(|(k, _)| k).unwrap_or(param);
            let key = percent_decode(key).ok_or(Unverifiable::InvalidEncoding)?;
            if OVERRIDES.iter().any(|o| key.eq_ignore_ascii_case(o)) {
                return Err(Unverifiable::QueryOverride);
            }
        }
    }
    let raw_db = path.strip_prefix('/').unwrap_or(path);
    let name = percent_decode(raw_db).ok_or(Unverifiable::InvalidEncoding)?;
    if name.is_empty() {
        return Err(Unverifiable::MissingDatabase);
    }
    Ok(DbTarget { port, name })
}

fn split_host_port(s: &str) -> Result<(&str, Option<&str>), Unverifiable> {
    if let Some(inner) = s.strip_prefix('[') {
        let (host, after) = inner.split_once(']').ok_or(Unverifiable::MalformedValue)?;
        return match after {
            "" => Ok((host, None)),
            _ => after
                .strip_prefix(':')
                .map(|p| (host, Some(p)))
                .ok_or(Unverifiable::MalformedValue),
        };
    }
    match s.split_once(':') {
        Some((h, p)) => Ok((h, Some(p))),
        None => Ok((s, None)),
    }
}

fn parse_port(p: &str) -> Option<u16> {
    if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    p.parse::<u16>().ok().filter(|p| *p != 0)
}

pub(crate) fn is_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a.is_loopback(),
        Ok(IpAddr::V6(a)) => {
            a == Ipv6Addr::LOCALHOST
                || a.to_ipv4_mapped()
                    .is_some_and(|m: Ipv4Addr| m.is_loopback())
        }
        Err(_) => false,
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let v = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let s = String::from_utf8(out).ok()?;
    (!s.contains('\0')).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Unverifiable as U;

    fn ok(url: &str) -> DbTarget {
        parse(url).unwrap_or_else(|e| panic!("{url}: {e:?}"))
    }

    #[test]
    fn accepted_forms() {
        assert_eq!(
            ok("postgres://localhost/app"),
            DbTarget {
                port: 5432,
                name: "app".into()
            }
        );
        assert_eq!(
            ok("POSTGRESQL://u:p@127.0.0.1:5433/App_DB"),
            DbTarget {
                port: 5433,
                name: "App_DB".into()
            }
        );
        assert_eq!(
            ok("postgres://[::1]:6000/x?sslmode=disable"),
            DbTarget {
                port: 6000,
                name: "x".into()
            }
        );
        assert_eq!(
            ok("postgres://LocalHost:1/d"),
            DbTarget {
                port: 1,
                name: "d".into()
            }
        );
        assert_eq!(ok("postgres://127.8.9.10/d").port, 5432);
        assert_eq!(ok("postgres://[::ffff:127.0.0.1]/d").name, "d");
        assert_eq!(ok("postgres://localhost/my%20db").name, "my db");
    }

    #[test]
    fn review_x9_rows_are_unverified() {
        assert_eq!(
            parse("postgres://u:p@ss@localhost:5434/app_pay"),
            Err(U::AmbiguousUserinfo)
        );
        assert!(parse("postgres://u:p/ss@localhost:5434/app_pay").is_err());
        assert_eq!(
            parse("postgres://u:p#ss@localhost:5434/app_pay"),
            Err(U::Fragment)
        );
        assert_eq!(
            parse("postgres://localhost/app?dbname=other"),
            Err(U::QueryOverride)
        );
        assert_eq!(
            parse("postgres://localhost/app?port=5434"),
            Err(U::QueryOverride)
        );
        assert_eq!(
            parse("postgres://localhost/app?host=/tmp"),
            Err(U::QueryOverride)
        );
        assert_eq!(
            parse("postgres://localhost/app?%68ost=x"),
            Err(U::QueryOverride)
        );
        assert_eq!(parse("postgres://%2Ftmp/app"), Err(U::EncodedHost));
    }

    #[test]
    fn rejected_forms() {
        assert_eq!(parse("mysql://localhost/x"), Err(U::UnsupportedScheme));
        assert_eq!(parse("localhost/x"), Err(U::UnsupportedScheme));
        assert_eq!(parse("postgres://db.internal/x"), Err(U::NonLoopbackHost));
        assert_eq!(parse("postgres://10.0.0.1/x"), Err(U::NonLoopbackHost));
        assert_eq!(parse("postgres://a,b/x"), Err(U::MultiHost));
        assert_eq!(parse("postgres:///x"), Err(U::SocketHost));
        assert_eq!(parse("postgres://localhost"), Err(U::MissingDatabase));
        assert_eq!(parse("postgres://localhost/"), Err(U::MissingDatabase));
        assert_eq!(parse("postgres://localhost:0/x"), Err(U::InvalidPort));
        assert_eq!(parse("postgres://localhost:70000/x"), Err(U::InvalidPort));
        assert_eq!(parse("postgres://localhost:/x"), Err(U::InvalidPort));
        assert_eq!(parse("postgres://localhost/%ff"), Err(U::InvalidEncoding));
        assert_eq!(parse("postgres://localhost/a%00"), Err(U::InvalidEncoding));
        assert_eq!(parse("postgres://localhost/a%2"), Err(U::InvalidEncoding));
        assert_eq!(parse("postgres://localhost/a%+f"), Err(U::InvalidEncoding));
    }

    #[test]
    fn errors_never_contain_input() {
        let secret = "CANARY_9f3a";
        let url = format!("postgres://user:{secret}@db.example/x");
        let err = parse(&url).unwrap_err();
        assert!(!format!("{err:?}").contains(secret));
    }
}

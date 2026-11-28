//! `nettop -L1 -m tcp -n -J state` parser: the listener inventory used when
//! netstat returns no socket table.
//!
//! macOS 27 returns an empty TCP socket table (`net.inet.tcp.pcblist_n`) to
//! process trees that include a non-platform binary, so netstat prints
//! nothing. nettop reads the kernel's network statistics instead and still
//! reports every listener with its PID.
//!
//! Output is one CSV record per line: a header (`,state,`), then for each
//! process a `name.pid` line followed by its flows, e.g.
//! `tcp4 127.0.0.1:3000<->*:*,Listen,`. IPv4 endpoints separate the port with
//! `:`, IPv6 endpoints with `.`. nettop reports dual-stack sockets as `tcp6`.

use crate::collectors::netstat::{Parsed, RawListener, parse_endpoint};
use crate::model::Family;

pub fn parse(text: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut pid: Option<u32> = None;
    for line in text.lines() {
        if line.starts_with(",state") {
            out.header = true;
            out.pid_column = true;
            continue;
        }
        let Some((flow, rest)) = line.split_once(',') else {
            continue;
        };
        let (family, endpoints) = if let Some(e) = flow.strip_prefix("tcp4 ") {
            (Family::Tcp4, e)
        } else if let Some(e) = flow.strip_prefix("tcp6 ") {
            (Family::Tcp6, e)
        } else {
            // A process line: `name.pid`. Names may contain dots.
            pid = flow
                .rsplit_once('.')
                .and_then(|(_, digits)| digits.parse::<u32>().ok())
                .filter(|p| *p > 0);
            continue;
        };
        if !rest
            .split(',')
            .next()
            .unwrap_or("")
            .eq_ignore_ascii_case("listen")
        {
            continue;
        }
        let local = endpoints.split_once("<->").map_or(endpoints, |(l, _)| l);
        let sep = if family == Family::Tcp4 { ':' } else { '.' };
        let Some((addr, port)) = parse_endpoint(local, sep) else {
            out.anomalies += 1;
            continue;
        };
        out.listeners.push(RawListener {
            family,
            addr,
            port,
            pid,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = ",state,
launchd.1,,
tcp6 *.22<->*.*,Listen,
tcp4 *:22<->*:*,Listen,
com.docker.back.7587,,
tcp6 *.3000<->*.*,Listen,
node.73525,,
tcp4 127.0.0.1:4062<->127.0.0.1:58257,Established,
tcp4 127.0.0.1:4011<->*:*,Listen,
tcp6 ::1.4012<->*.*,Listen,
tcp6 fe80::1%en10.5000<->*.*,Listen,
tcp4 nonsense<->*:*,Listen,
";

    #[test]
    fn listeners_with_pids() {
        let p = parse(SAMPLE);
        assert!(p.header && p.pid_column);
        assert_eq!(p.anomalies, 1);
        let find = |port| p.listeners.iter().find(|l| l.port == port).unwrap();
        assert_eq!(find(22).pid, Some(1));
        assert_eq!(find(3000).pid, Some(7587), "name with dots");
        assert_eq!(find(3000).addr, None);
        assert_eq!(
            find(4011),
            &RawListener {
                family: Family::Tcp4,
                addr: Some("127.0.0.1".parse().unwrap()),
                port: 4011,
                pid: Some(73525)
            }
        );
        assert_eq!(find(4012).addr, Some("::1".parse().unwrap()));
        assert_eq!(find(5000).addr, Some("fe80::1".parse().unwrap()));
        assert!(
            p.listeners.iter().all(|l| l.port != 4062),
            "established skipped"
        );
        assert_eq!(p.listeners.len(), 6);
    }

    #[test]
    fn empty_output_has_no_header() {
        let p = parse("");
        assert!(!p.header);
        assert!(p.listeners.is_empty());
    }
}

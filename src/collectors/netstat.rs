//! `netstat -anvW -p tcp` parser.
//!
//! The first six columns are the classic BSD layout. The PID is the
//! `:<digits>` suffix of the token at the header-derived offset of
//! `process:pid`, counted from the right, because process names may contain
//! spaces or be empty. Names are never taken from netstat.

use std::net::IpAddr;

use crate::model::Family;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawListener {
    pub family: Family,
    pub addr: Option<IpAddr>,
    pub port: u16,
    pub pid: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub listeners: Vec<RawListener>,
    /// False when the output has no table header at all.
    pub header: bool,
    /// False when the header has no recognisable PID column.
    pub pid_column: bool,
    /// LISTEN rows that could not be parsed.
    pub anomalies: usize,
    /// Socket rows of any state (nettop only); zero means nothing was visible.
    pub flows: usize,
}

pub fn parse(text: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut pid_offset: Option<usize> = None;
    let mut seen_header = false;
    for line in text.lines() {
        if line.starts_with("Proto") {
            seen_header = true;
            let tokens: Vec<&str> = line.split_whitespace().collect();
            pid_offset = tokens
                .iter()
                .position(|t| *t == "process:pid" || *t == "pid")
                .map(|i| tokens.len() - 1 - i);
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 6 || tokens[5] != "LISTEN" {
            continue;
        }
        let family = match tokens[0] {
            "tcp4" => Family::Tcp4,
            "tcp6" => Family::Tcp6,
            "tcp46" => Family::Tcp46,
            _ => continue,
        };
        let Some((addr, port)) = parse_endpoint(tokens[3], '.') else {
            out.anomalies += 1;
            continue;
        };
        let pid = pid_offset.and_then(|off| {
            let idx = tokens.len().checked_sub(off + 1)?;
            if idx < 6 {
                return None;
            }
            // `name:1234` (macOS 26 and later) or a bare `1234` (macOS 15).
            let token = tokens[idx];
            let digits = token.rsplit_once(':').map_or(token, |(_, d)| d);
            digits.parse::<u32>().ok().filter(|p| *p > 0)
        });
        out.listeners.push(RawListener {
            family,
            addr,
            port,
            pid,
        });
    }
    out.header = seen_header;
    out.pid_column = seen_header && pid_offset.is_some();
    out
}

/// Split `addr<sep>port`; `*` and unspecified addresses mean any address.
pub(crate) fn parse_endpoint(s: &str, sep: char) -> Option<(Option<IpAddr>, u16)> {
    let (addr, port) = s.rsplit_once(sep)?;
    let port = port.parse::<u16>().ok().filter(|p| *p > 0)?;
    if addr == "*" {
        return Some((None, port));
    }
    let addr = addr.split('%').next()?;
    let ip: IpAddr = addr.parse().ok()?;
    let ip = if ip.is_unspecified() { None } else { Some(ip) };
    Some((ip, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/netstat-macos26.txt");

    #[test]
    fn macos26_fixture() {
        let p = parse(FIXTURE);
        assert!(p.pid_column);
        assert_eq!(p.anomalies, 0);
        let find = |port| p.listeners.iter().find(|l| l.port == port).unwrap();
        assert_eq!(
            find(47001),
            &RawListener {
                family: Family::Tcp4,
                addr: Some("127.0.0.1".parse().unwrap()),
                port: 47001,
                pid: Some(11143)
            }
        );
        assert_eq!(find(47002).family, Family::Tcp46);
        assert_eq!(find(47002).addr, None);
        assert_eq!(find(47004).addr, Some("::1".parse().unwrap()));
        assert_eq!(find(51592).pid, Some(6037), "name with spaces");
        assert_eq!(find(35229).pid, Some(35229), "empty name of exited binder");
        assert_eq!(
            find(5000).addr,
            Some("fe80::1".parse().unwrap()),
            "scope id stripped"
        );
        assert!(
            p.listeners.iter().all(|l| l.port != 62000),
            "established rows skipped"
        );
    }

    #[test]
    fn macos15_pid_epid_layout() {
        let text = "Active Internet connections (including servers)
Proto Recv-Q Send-Q  Local Address          Foreign Address        (state)          rxbytes      txbytes  rhiwat  shiwat    pid   epid state  options           gencnt    flags   flags1 usecnt rtncnt fltrs
tcp4       0      0  127.0.0.1.47001        *.*                    LISTEN                 0            0  131072  131072  11143      0 00100 00000106 000000000000ab12 00000000 00000800      1      0 000001
tcp46      0      0  *.47002                *.*                    LISTEN                 0            0  131072  131072    517      0 00100 00000106 000000000000ab13 00000000 00000800      1      0 000001
";
        let p = parse(text);
        assert!(p.pid_column);
        assert_eq!(p.anomalies, 0);
        assert_eq!(p.listeners[0].pid, Some(11143));
        assert_eq!(p.listeners[1].pid, Some(517));
        assert_eq!(p.listeners[1].addr, None);
    }

    #[test]
    fn unknown_header_keeps_inventory_without_pids() {
        let text = "Active Internet connections\nProto Recv-Q Send-Q  Local Address  Foreign Address  (state)\ntcp4 0 0 127.0.0.1.3000 *.* LISTEN\n";
        let p = parse(text);
        assert!(!p.pid_column);
        assert_eq!(p.listeners.len(), 1);
        assert_eq!(p.listeners[0].pid, None);
    }

    #[test]
    fn garbage_is_ignored() {
        let p = parse("garbage\n\u{0}\u{1}\ntcp4 0 0 nonsense *.* LISTEN\n");
        assert_eq!(p.listeners.len(), 0);
        assert_eq!(p.anomalies, 1);
    }

    #[test]
    fn truncated_ipv6_address_is_an_anomaly() {
        let text = "Proto Recv-Q Send-Q  Local Address  Foreign Address  (state)\ntcp6 0 0 fe80::5c16:88ff:.51085 *.* LISTEN\n";
        assert_eq!(parse(text).anomalies, 1);
    }
}

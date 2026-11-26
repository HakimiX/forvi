//! Parser for `lsof -nP -a -iTCP:<ports> -sTCP:LISTEN -FpcPn` output, used
//! only to confirm the current holders of suspect listening sockets.

use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holding {
    pub pid: u32,
    pub addr: Option<IpAddr>,
    pub port: u16,
}

pub fn parse(text: &str) -> Vec<Holding> {
    let mut out = Vec::new();
    let mut pid: Option<u32> = None;
    for line in text.lines() {
        let Some(tag) = line.chars().next() else {
            continue;
        };
        let value = &line[tag.len_utf8()..];
        match tag {
            'p' => pid = value.parse().ok(),
            'n' => {
                if let (Some(pid), Some((addr, port))) = (pid, parse_name(value)) {
                    out.push(Holding { pid, addr, port });
                }
            }
            _ => {}
        }
    }
    out.sort_by_key(|h| (h.port, h.pid));
    out.dedup();
    out
}

fn parse_name(s: &str) -> Option<(Option<IpAddr>, u16)> {
    // Listening sockets have no "->" peer part.
    if s.contains("->") {
        return None;
    }
    let (addr, port) = s.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    let addr = addr.trim_start_matches('[').trim_end_matches(']');
    if addr == "*" {
        return Some((None, port));
    }
    let ip: IpAddr = addr.parse().ok()?;
    Some(((!ip.is_unspecified()).then_some(ip), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_holders() {
        let text = "p40254\ncPython\nf3\nPTCP\nn127.0.0.1:47401\np40255\ncPython\nf3\nPTCP\nn[::1]:47402\nf4\nPTCP\nn*:47403\n";
        let h = parse(text);
        assert_eq!(h.len(), 3);
        assert_eq!(
            h[0],
            Holding {
                pid: 40254,
                addr: Some("127.0.0.1".parse().unwrap()),
                port: 47401
            }
        );
        assert_eq!(h[1].addr, Some("::1".parse().unwrap()));
        assert_eq!(
            h[2],
            Holding {
                pid: 40255,
                addr: None,
                port: 47403
            }
        );
    }

    #[test]
    fn ignores_garbage() {
        assert!(parse("xyz\nn1.2.3.4:5\np\n\n").is_empty());
    }
}

//! Property tests (testing.md §4): parser totality, secret safety,
//! normalisation and sanitisation.

use forvi::collectors::{docker, env, git, lsof, netstat, postgres};
use forvi::model::PathObs;
use forvi::output::sanitize;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(
        std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(1000)
    ))]

    #[test]
    fn p1_parsers_are_total(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let text = String::from_utf8_lossy(&bytes);
        let _ = git::parse(&bytes);
        let _ = env::parse(&text, &["PORT", "DATABASE_URL"]);
        let _ = postgres::parse(&text);
        let _ = netstat::parse(&text);
        let _ = lsof::parse(&text);
        let _ = docker::parse_response(&bytes);
        let _ = docker::parse_endpoint(&bytes);
        let _ = docker::parse_containers(&bytes, &|p| PathObs::Live(p.to_path_buf()));
        let _ = forvi::config::parse(&text, std::path::Path::new("/"));
    }

    #[test]
    fn p1_structured_inputs_are_total(s in "[a-z:/@?#%\\[\\]=&.,0-9 ]{0,80}") {
        let _ = postgres::parse(&format!("postgres://{s}"));
        let _ = env::parse(&format!("PORT={s}\nDATABASE_URL=\"{s}"), &["PORT", "DATABASE_URL"]);
    }

    #[test]
    fn p2_git_round_trip(paths in proptest::collection::vec("/[a-zA-Z0-9 _\\n.-]{1,30}", 1..6), locked in any::<bool>()) {
        let mut raw = Vec::new();
        for p in &paths {
            raw.extend_from_slice(format!("worktree {p}\0HEAD abc\0branch refs/heads/b\0").as_bytes());
            if locked { raw.extend_from_slice(b"locked why\0"); }
            raw.push(0);
        }
        let recs = git::parse(&raw).unwrap();
        prop_assert_eq!(recs.len(), paths.len());
        for (r, p) in recs.iter().zip(&paths) {
            prop_assert_eq!(r.path.to_str().unwrap(), p.as_str());
            prop_assert_eq!(r.locked.is_some(), locked);
        }
    }

    #[test]
    fn p3_secrets_never_escape_the_parser(pass in "[A-Za-z0-9!*()_~.-]{0,20}", q in "[a-z]{0,8}") {
        let canary = format!("CANARY{pass}");
        for url in [
            format!("postgres://user:{canary}@localhost:5433/app?sslmode={canary}"),
            format!("postgres://user:{canary}@db.example/app"),
            format!("postgres://user:{canary}@@localhost/app"),
            format!("postgres://localhost/app?{q}={canary}"),
        ] {
            let rendered = format!("{:?}", postgres::parse(&url));
            prop_assert!(!rendered.contains(&canary), "{}", rendered);
        }
    }

    #[test]
    fn p4_loopback_spellings_normalise(port in 1u16.., name in "[a-zA-Z0-9_]{1,12}") {
        let hosts = ["localhost", "LOCALHOST", "127.0.0.1", "127.1.2.3", "[::1]", "[::ffff:127.0.0.1]"];
        let first = postgres::parse(&format!("postgres://{}:{port}/{name}", hosts[0])).unwrap();
        for h in hosts {
            prop_assert_eq!(&postgres::parse(&format!("postgresql://u:p@{h}:{port}/{name}")).unwrap(), &first);
        }
        let other = postgres::parse(&format!("postgres://localhost:{port}/{name}x")).unwrap();
        prop_assert_ne!(other, first);
    }

    #[test]
    fn p6_sanitised_text_has_no_controls(s in any::<String>(), max in 1usize..64) {
        let out = sanitize::line(&s, max);
        let bad = out.chars().any(|c| c.is_control() || ('\u{202A}'..='\u{202E}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c));
        prop_assert!(!bad, "control character in {:?}", out);
        prop_assert!(out.chars().count() <= max + 1);
    }
}

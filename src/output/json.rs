//! Versioned JSON output (schema v1).

use crate::report::{Report, SCHEMA_VERSION};
use crate::scan::FatalError;

pub fn report(r: &Report) -> String {
    serde_json::to_string_pretty(r).expect("report serialises")
}

/// Document printed on stdout for fatal errors with `--json`.
pub fn error(e: &FatalError) -> String {
    let doc = serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "status": "error",
        "error": {
            "kind": e.kind(),
            "message": e.to_string(),
            "guidance": e.guidance(),
        }
    });
    serde_json::to_string_pretty(&doc).expect("error serialises")
}

#[cfg(test)]
mod tests {
    use crate::report::Report;

    #[test]
    fn published_schema_matches_types() {
        let schema = schemars::schema_for!(Report);
        let text = serde_json::to_string_pretty(&schema).unwrap() + "\n";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/schema/report-v1.schema.json");
        if std::env::var_os("FORVI_BLESS").is_some() {
            std::fs::write(path, &text).unwrap();
        }
        let committed = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            committed == text,
            "schema/report-v1.schema.json is stale; rerun with FORVI_BLESS=1"
        );
    }
}

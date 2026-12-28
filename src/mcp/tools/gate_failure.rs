//! Line-number-immune failure fingerprinting and tracked workspace file hashing.

use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use crate::mcp::state::ServerState;

const MAX_DIAGNOSTIC_LINES: usize = 5;
const SUMMARY_MAX_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FailureFingerprint {
    pub signature_hash: String,
    pub summary: String,
    pub files_hash: String,
}

fn strip_hex_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"0x[0-9a-fA-F]+").unwrap_or_else(|_| unreachable!()))
}

fn strip_span_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?::\d+(?::\d+)?|\(\d+\s*,\s*\d+\)|\bline\s+\d+\b)").unwrap_or_else(|_| unreachable!())
    })
}

fn strip_duration_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b\d+(?:\.\d+)?\s*(?:ms|s)\b").unwrap_or_else(|_| unreachable!()))
}

fn normalize_diagnostic_line(line: &str) -> String {
    let lower = line.trim().replace('\\', "/").to_ascii_lowercase();
    let no_hex = strip_hex_regex().replace_all(&lower, "<hex>");
    let no_span = strip_span_regex().replace_all(&no_hex, "");
    let no_dur = strip_duration_regex().replace_all(&no_span, "<t>");
    no_dur.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn contains_zero_passed(lower: &str) -> bool {
    for needle in ["0 passed", "0 tests passed"] {
        let mut pos = 0;
        while let Some(idx) = lower[pos..].find(needle) {
            let abs = pos + idx;
            let end = abs + needle.len();
            let before_ok = lower[..abs]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            let after_ok = lower[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            if before_ok && after_ok && !lower[..abs].trim_end().ends_with("not") {
                return true;
            }
            pos = end;
        }
    }
    false
}

fn extract_failing_tests(output: &str) -> BTreeSet<String> {
    let mut tests = BTreeSet::new();
    let mut in_rust_failures = false;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("test result:") {
            in_rust_failures = false;
            continue;
        }
        if trimmed == "failures:" {
            in_rust_failures = true;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("test ")
            && let Some(name) = rest.strip_suffix(" ... FAILED")
        {
            tests.insert(name.trim().to_string());
            continue;
        }
        if in_rust_failures {
            let name = trimmed.trim_start_matches('-').trim();
            if !name.is_empty() && !name.contains(' ') && !name.ends_with(':') {
                tests.insert(name.to_string());
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("FAILED ") {
            let id = rest.split(" - ").next().unwrap_or(rest).trim();
            let norm = normalize_diagnostic_line(id);
            if !norm.is_empty() {
                tests.insert(norm);
            }
        } else if let Some(rest) = trimmed.strip_prefix("--- FAIL: ") {
            let id = rest.split_whitespace().next().unwrap_or(rest).trim();
            let norm = normalize_diagnostic_line(id);
            if !norm.is_empty() {
                tests.insert(norm);
            }
        } else if let Some(rest) = trimmed
            .strip_prefix("FAIL ")
            .or_else(|| trimmed.strip_prefix("FAIL\t"))
        {
            let id = rest.split_whitespace().next().unwrap_or(rest).trim();
            let norm = normalize_diagnostic_line(id);
            if !norm.is_empty() {
                tests.insert(norm);
            }
        } else if let Some(rest) = trimmed
            .strip_prefix("● ")
            .or_else(|| trimmed.strip_prefix("× "))
            .or_else(|| trimmed.strip_prefix("✕ "))
            .or_else(|| trimmed.strip_prefix("✖ "))
        {
            let norm = normalize_diagnostic_line(rest);
            if !norm.is_empty() {
                tests.insert(norm);
            }
        } else if let Some(rest) = trimmed.strip_prefix("not ok ") {
            let norm = normalize_diagnostic_line(rest);
            if !norm.is_empty() {
                tests.insert(norm);
            }
        }
    }
    tests
}

fn is_diagnostic_line(trimmed: &str, lower: &str) -> bool {
    trimmed.contains("error[E")
        || trimmed.contains("error TS")
        || trimmed.contains("AssertionError")
        || trimmed.contains("ERR_ASSERTION")
        || trimmed.contains("TypeError:")
        || trimmed.contains("ValueError:")
        || trimmed.contains("ImportError:")
        || trimmed.contains("SyntaxError:")
        || trimmed.contains("AttributeError:")
        || trimmed.contains("KeyError:")
        || trimmed.contains("ReferenceError:")
        || trimmed.contains("Exception:")
        || trimmed.contains("panicked at")
        || lower.starts_with("error:")
        || trimmed.starts_with("panic:")
        || trimmed.starts_with("fatal error:")
        || trimmed.starts_with("failed:")
        || trimmed.starts_with("e: file://")
        || trimmed.starts_with("FAIL ")
        || trimmed.starts_with("FAIL\t")
        || trimmed.starts_with("FAILED ")
        || trimmed.starts_with("not ok ")
        || trimmed.starts_with("✖ ")
        || contains_zero_passed(lower)
}

fn extract_diagnostics(output: &str) -> BTreeSet<String> {
    let mut diags = BTreeSet::new();
    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || (trimmed.starts_with("test ") && trimmed.ends_with("... ok")) {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if contains_zero_passed(&lower) {
            diags.insert("zero_passed".to_string());
            continue;
        }
        if is_diagnostic_line(trimmed, &lower) {
            let norm = normalize_diagnostic_line(trimmed);
            if !norm.is_empty() {
                diags.insert(norm);
                if diags.len() >= MAX_DIAGNOSTIC_LINES {
                    break;
                }
            }
        }
    }
    diags
}

pub(crate) fn hex_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{:02x}", b);
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_digest(&hasher.finalize())
}

fn truncate_summary(text: &str) -> String {
    if text.chars().count() <= SUMMARY_MAX_CHARS {
        return text.to_string();
    }
    let prefix: String = text.chars().take(SUMMARY_MAX_CHARS.saturating_sub(3)).collect();
    format!("{}...", prefix)
}

pub(crate) fn compute_tracked_files_hash(proj_path: &Path, state: &ServerState) -> String {
    let mut paths = BTreeSet::new();
    for f in state.modified_files.iter().chain(state.authorized_files.iter()) {
        if !f.trim().is_empty() {
            paths.insert(f.as_str());
        }
    }
    if paths.is_empty() {
        return String::new();
    }
    let mut hasher = Sha256::new();
    for rel in paths {
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        match fs::read(proj_path.join(rel)) {
            Ok(bytes) => hasher.update(&bytes),
            Err(_) => hasher.update(b"<missing>"),
        }
        hasher.update(b"\0");
    }
    hex_digest(&hasher.finalize())
}

pub(crate) fn fingerprint_failure(
    output: Option<&str>,
    exit_code: Option<i64>,
    fallback_reason: &str,
    proj_path: &Path,
    state: &ServerState,
) -> FailureFingerprint {
    let mut tokens: Vec<String> = Vec::new();
    let mut summary = String::new();

    if let Some(raw) = output.filter(|s| !s.trim().is_empty()) {
        let tests = extract_failing_tests(raw);
        let diags = extract_diagnostics(raw);
        let has_tests = !tests.is_empty();
        if has_tests {
            let joined = tests.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            summary = truncate_summary(&format!("tests: {}", joined));
            tokens.extend(tests.into_iter().map(|t| format!("test:{}", t)));
        }
        let kept_diags: Vec<String> = if has_tests {
            diags
                .into_iter()
                .filter(|d| {
                    d.contains("error[e")
                        || d.contains("error ts")
                        || d.starts_with("error:")
                })
                .collect()
        } else {
            diags.into_iter().collect()
        };
        if !kept_diags.is_empty() {
            if summary.is_empty()
                && let Some(first) = kept_diags.first()
            {
                summary = truncate_summary(first);
            }
            tokens.extend(kept_diags.into_iter().map(|d| format!("diag:{}", d)));
        }
    }

    if tokens.is_empty() {
        let fallback = if let Some(code) = exit_code.filter(|&c| c != 0) {
            format!("exit_code:{}", code)
        } else {
            fallback_reason.trim().to_ascii_lowercase()
        };
        summary = truncate_summary(&fallback);
        tokens.push(fallback);
    }

    FailureFingerprint {
        signature_hash: sha256_hex(tokens.join("\n").as_bytes()),
        summary,
        files_hash: compute_tracked_files_hash(proj_path, state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fingerprint_ignores_line_numbers_durations_and_hex() {
        let dir = std::env::temp_dir().join(format!("ag_fp_shift_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let state = ServerState::new();

        let out1 = "error[E0425]: cannot find value `x` at src/lib.rs:10:5 (0.12s) ptr=0x7fff01";
        let out2 = r"error[E0425]: cannot find value `x` at src\lib.rs:88:12 (2.45s) ptr=0xdeadbeef";
        let fp1 = fingerprint_failure(Some(out1), Some(1), "failed", &dir, &state);
        let fp2 = fingerprint_failure(Some(out2), Some(1), "failed", &dir, &state);
        assert_eq!(fp1.signature_hash, fp2.signature_hash);
        assert!(fp1.files_hash.is_empty());

        // "10 passed" must NOT falsely trigger zero_passed
        assert!(!contains_zero_passed("test result: failed. 10 passed; 1 failed"));
        assert!(contains_zero_passed("test result: ok. 0 passed; 0 failed"));
        assert!(contains_zero_passed("0 tests passed"));
        assert!(!contains_zero_passed("not 0 passed"));

        // Same pytest failing test with different assertion payload keeps same signature
        let py1 = "FAILED tests/test_api.py::test_timeout - AssertionError: 500 != 200";
        let py2 = "FAILED tests/test_api.py::test_timeout - AssertionError: 501 != 200";
        let fpy1 = fingerprint_failure(Some(py1), Some(1), "f", &dir, &state);
        let fpy2 = fingerprint_failure(Some(py2), Some(1), "f", &dir, &state);
        assert_eq!(fpy1.signature_hash, fpy2.signature_hash);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_fingerprint_extracts_distinct_tests_and_tracks_file_hash() {
        let dir = std::env::temp_dir().join(format!("ag_fp_tests_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let target = dir.join("src/lib.rs");
        fs::write(&target, "pub fn a() -> i32 { 1 }\n").unwrap();

        let mut state = ServerState::new();
        state.authorized_files.push("src/lib.rs".to_string());

        let rust_a = "test auth::test_login ... FAILED\nfailures:\n    auth::test_login\ntest result: FAILED.";
        let pytest_b = "FAILED tests/test_api.py::test_timeout - AssertionError: 500 != 200";
        let jest_c = "FAIL src/app.test.ts\n× renders dashboard (14ms)";
        let fp_a = fingerprint_failure(Some(rust_a), Some(1), "f", &dir, &state);
        let fp_b = fingerprint_failure(Some(pytest_b), Some(1), "f", &dir, &state);
        let fp_c = fingerprint_failure(Some(jest_c), Some(1), "f", &dir, &state);
        assert_ne!(fp_a.signature_hash, fp_b.signature_hash);
        assert_ne!(fp_b.signature_hash, fp_c.signature_hash);
        assert!(fp_a.summary.contains("auth::test_login"));
        assert!(!fp_a.files_hash.is_empty());

        fs::write(&target, "pub fn a() -> i32 { 2 }\n").unwrap();
        let fp_a2 = fingerprint_failure(Some(rust_a), Some(1), "f", &dir, &state);
        assert_eq!(fp_a.signature_hash, fp_a2.signature_hash);
        assert_ne!(fp_a.files_hash, fp_a2.files_hash);

        // Distinct Python/JS errors must produce distinct signatures instead of colliding on exit_code:1
        let py_type = "TypeError: unsupported operand type(s) for +: 'int' and 'str'";
        let py_val = "ValueError: invalid literal for int() with base 10";
        let fp_t = fingerprint_failure(Some(py_type), Some(1), "f", &dir, &state);
        let fp_v = fingerprint_failure(Some(py_val), Some(1), "f", &dir, &state);
        assert_ne!(fp_t.signature_hash, fp_v.signature_hash);

        // Distinct Node --test / generic stderr errors must NOT collapse into exit_code:1
        let node_a = "not ok 1 - handles token\nError: expected 200 to equal 401\nERR_ASSERTION";
        let node_b = "not ok 2 - handles cookie\nError: missing SameSite attribute";
        let fp_na = fingerprint_failure(Some(node_a), Some(1), "f", &dir, &state);
        let fp_nb = fingerprint_failure(Some(node_b), Some(1), "f", &dir, &state);
        assert_ne!(fp_na.signature_hash, fp_nb.signature_hash);
        assert!(!fp_na.summary.starts_with("exit_code:"), "got {}", fp_na.summary);
        let panic_a = "panic: nil pointer dereference at pkg/a.go:10";
        let panic_b = "panic: nil pointer dereference at pkg/a.go:99";
        let fp_pa = fingerprint_failure(Some(panic_a), Some(1), "f", &dir, &state);
        let fp_pb = fingerprint_failure(Some(panic_b), Some(1), "f", &dir, &state);
        assert_eq!(fp_pa.signature_hash, fp_pb.signature_hash);
        assert!(fp_pa.summary.contains("panic:"));

        // exit_code=0 with missing keyword must record keyword_missing fallback instead of exit_code:0
        let fp_kw = fingerprint_failure(Some("all green"), Some(0), "keyword_missing:pass 9", &dir, &state);
        assert_eq!(fp_kw.summary, "keyword_missing:pass 9");

        // All-caps ERROR: stderr line must extract real text instead of collapsing to exit_code:1
        let err_a = "ERROR: test_alpha failed at line 10";
        let err_b = "ERROR: test_alpha failed at line 99";
        let err_c = "ERROR: test_beta failed at line 10";
        let fp_ea = fingerprint_failure(Some(err_a), Some(1), "f", &dir, &state);
        let fp_eb = fingerprint_failure(Some(err_b), Some(1), "f", &dir, &state);
        let fp_ec = fingerprint_failure(Some(err_c), Some(1), "f", &dir, &state);
        assert_eq!(fp_ea.signature_hash, fp_eb.signature_hash);
        assert_ne!(fp_ea.signature_hash, fp_ec.signature_hash);
        assert!(fp_ea.summary.starts_with("error:"), "got {}", fp_ea.summary);

        // FAIL <file>:<line> collapses different line numbers while pytest ::test IDs stay distinct
        let fp_line1 = fingerprint_failure(Some("FAIL tests/foo.mjs:10"), Some(1), "f", &dir, &state);
        let fp_line2 = fingerprint_failure(Some("FAIL tests/foo.mjs:42"), Some(1), "f", &dir, &state);
        assert_eq!(fp_line1.signature_hash, fp_line2.signature_hash);
        let fp_py1 = fingerprint_failure(Some("FAILED tests/test_api.py::test_timeout - err"), Some(1), "f", &dir, &state);
        let fp_py2 = fingerprint_failure(Some("FAILED tests/test_api.py::test_auth - err"), Some(1), "f", &dir, &state);
        assert_ne!(fp_py1.signature_hash, fp_py2.signature_hash);

        let _ = fs::remove_dir_all(&dir);
    }
}

//! Unit tests for static test-safety, mock integrity, and persistence boundary analyzer.

use super::test_safety::{
    analyze_file_safety, analyze_verification_command, SafetySeverity,
};

#[test]
fn test_mock_namespace_mismatch_and_opt_out_suppression() {
    let py_bad = "from unittest.mock import patch\nfrom launcher.launcher_window_state import hide_window_to_tray\n\ndef test_hide_window():\n    with patch(\"launcher_window_state.save_data\") as mock_save:\n        hide_window_to_tray(None)\n        mock_save.assert_called_once()\n";
    let r_bad = analyze_file_safety(py_bad, "tests/test_tray.py");
    assert!(r_bad.has_blockers() && r_bad.findings[0].code == "TEST_MOCK_NAMESPACE_MISMATCH" && r_bad.findings[0].severity == SafetySeverity::Block);

    let py_patch_obj = "from unittest.mock import patch\nimport launcher.launcher_window_state as lws\n\ndef test_hide_window_safe():\n    with patch.object(lws, \"save_data\") as mock_save:\n        mock_save()\n        mock_save.assert_called_once()\n";
    assert!(analyze_file_safety(py_patch_obj, "tests/test_tray.py").findings.is_empty());

    let py_qual = "from unittest.mock import patch\nfrom launcher.launcher_window_state import hide_window_to_tray\n\ndef test_hide_window_qualified():\n    with patch(\"launcher.launcher_window_state.save_data\") as mock_save:\n        hide_window_to_tray(None)\n        mock_save.assert_called_once()\n";
    assert!(!analyze_file_safety(py_qual, "tests/test_tray.py").has_blockers());

    let js_bad = "import { saveAccounts } from '../proxy/storage';\njest.mock('./storage');\ntest('saves safely', () => { expect(saveAccounts).toBeDefined(); });\n";
    let r_js = analyze_file_safety(js_bad, "tests/storage.test.ts");
    assert!(r_js.has_blockers() && r_js.findings.iter().any(|f| f.code == "TEST_MOCK_NAMESPACE_MISMATCH"));

    let opt_out = "from launcher.launcher_window_state import hide_window_to_tray\nfrom unittest.mock import patch\n\ndef test_intentional():\n    with patch(\"launcher_window_state.save_data\") as m:  # test-safety-allow: mock-namespace\n        m()\n        m.assert_called_once()\n";
    assert!(!analyze_file_safety(opt_out, "tests/test_tray.py").has_blockers());

    let mixed_opt = "from launcher.launcher_window_state import hide_window_to_tray\nfrom unittest.mock import patch\n\ndef test_mixed():\n    with patch(\"launcher_window_state.save_data\") as m1:  # test-safety-allow: mock-namespace\n        m1()\n        m1.assert_called_once()\n    with patch(\"launcher_window_state.other_fn\") as m2:\n        m2()\n        m2.assert_called_once()\n";
    assert!(analyze_file_safety(mixed_opt, "tests/test_tray.py").has_blockers());
}

#[test]
fn test_side_effect_mock_unsandboxed_state_and_persistence_advisories() {
    let r_unv = analyze_file_safety("from unittest.mock import patch\ndef test_save_without_assert():\n    with patch(\"pkg.mod.save_data\"):\n        assert True\n", "tests/test_store.py");
    assert!(!r_unv.has_blockers() && r_unv.findings.iter().any(|f| f.code == "TEST_UNVERIFIED_SIDE_EFFECT_MOCK"));
    let r_ver = analyze_file_safety("from unittest.mock import patch\ndef test_save_with_assert():\n    with patch(\"pkg.mod.save_data\") as m:\n        m()\n        m.assert_called_once()\n", "tests/test_store.py");
    assert!(!r_ver.findings.iter().any(|f| f.code == "TEST_UNVERIFIED_SIDE_EFFECT_MOCK"));

    let r_py_live = analyze_file_safety("import os\ndef test_reads_live_appdata():\n    p = os.path.join(os.environ[\"APPDATA\"], \"antigravity\", \"profiles.json\")\n    assert p\n", "tests/test_paths.py");
    assert!(!r_py_live.has_blockers() && r_py_live.findings.iter().any(|f| f.code == "TEST_UNSANDBOXED_REAL_STATE"));
    assert!(analyze_file_safety("import os\nimport tempfile\ndef test_isolated_tmp():\n    with tempfile.TemporaryDirectory() as tmp:\n        assert os.path.isdir(tmp)\n", "tests/test_paths.py").findings.is_empty());
    assert!(analyze_file_safety("fn test_live_config() { let _p = dirs::config_dir(); }\n", "src/config_test.rs").findings.iter().any(|f| f.code == "TEST_UNSANDBOXED_REAL_STATE"));

    let r_naive = analyze_file_safety("import json\ndef save_data(path, data):\n    with open(path + \".bak\", \"w\") as f:\n        json.dump(data, f)\n", "launcher/launcher_storage.py");
    assert!(r_naive.findings.iter().any(|f| f.code == "PERSISTENCE_OVERWRITE_SAFETY"));
    assert!(analyze_file_safety("import json, os\ndef save_data(path, data):\n    tmp = path + \".tmp\"\n    with open(tmp, \"w\") as f:\n        json.dump(data, f)\n    os.replace(tmp, path)\n", "launcher/launcher_storage.py").findings.is_empty());
}

#[test]
fn test_verification_command_blocks_prod_and_allows_safe_tests() {
    let b1 = analyze_verification_command("NODE_ENV=production npm test");
    assert!(b1.has_blockers() && b1.findings[0].code == "VERIFY_COMMAND_PROD_TARGET");
    assert!(analyze_verification_command("psql -c \"DROP DATABASE app\"").has_blockers());
    assert!(!analyze_verification_command("python -m unittest tests.test_tray -v").has_blockers());
    assert!(!analyze_verification_command("cargo test --bin agent-guidance").has_blockers());
}

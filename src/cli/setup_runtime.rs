use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

use crate::ml::embeddings::providers::resolve_provider_candidates;
use super::setup_runtime_archive::{promote_staged_lib, stage_libs_from_archive};
#[cfg(test)]
use super::setup_runtime_archive::{archive_filename_for_url, validate_extracted_tree, verify_sha256_file};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuntimeSetupOptions {
    pub force: bool,
    pub cpu_only: bool,
    pub url: Option<String>,
    pub sha256: Option<String>,
}

struct RuntimeArtifactSpec {
    label: &'static str,
    url: &'static str,
    sha256: &'static str,
}

fn pinned_runtime_spec(os: &str, arch: &str, cpu_only: bool) -> Option<RuntimeArtifactSpec> {
    match (os, arch, cpu_only) {
        ("windows", "x86_64", false) => Some(RuntimeArtifactSpec {
            label: "onnxruntime-directml 1.24.4 (win_amd64)",
            url: "https://files.pythonhosted.org/packages/88/ea/33814eb0ec96775eda4c1d30b0d86e91d7d2cd0d84c66d3915aef0e06fa3/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl",
            sha256: "f2ecb68b7b7b259d2ef3112ae760149f9b5a1e7c0fbb73d539da6250a648a614",
        }),
        ("windows", "x86_64", true) => Some(RuntimeArtifactSpec {
            label: "onnxruntime 1.24.4 (win_amd64 CPU)",
            url: "https://files.pythonhosted.org/packages/8b/f4/6b89e297b93704345f0f3f8c62229bee323ef25682a3f9b4f89a39324950/onnxruntime-1.24.4-cp312-cp312-win_amd64.whl",
            sha256: "535b29475ca42b593c45fbb2152fbf1cdf3f287315bf650e6a724a0a1d065cdb",
        }),
        ("linux", "x86_64", _) => Some(RuntimeArtifactSpec {
            label: "onnxruntime 1.24.4 (manylinux x86_64)",
            url: "https://files.pythonhosted.org/packages/6d/ab/5b68110e0460d73fad814d5bd11c7b1ddcce5c37b10177eb264d6a36e331/onnxruntime-1.24.4-cp312-cp312-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
            sha256: "0d640eb9f3782689b55cfa715094474cd5662f2f137be6a6f847a594b6e9705c",
        }),
        ("linux", "aarch64", _) => Some(RuntimeArtifactSpec {
            label: "onnxruntime 1.24.4 (manylinux aarch64)",
            url: "https://files.pythonhosted.org/packages/aa/60/c4d1c8043eb42f8a9aa9e931c8c293d289c48ff463267130eca97d13357f/onnxruntime-1.24.4-cp312-cp312-manylinux_2_27_aarch64.manylinux_2_28_aarch64.whl",
            sha256: "1a5c5a544b22f90859c88617ecb30e161ee3349fcc73878854f43d77f00558b5",
        }),
        ("macos", "aarch64", _) => Some(RuntimeArtifactSpec {
            label: "onnxruntime 1.24.4 (macosx arm64)",
            url: "https://files.pythonhosted.org/packages/d7/38/31db1b232b4ba960065a90c1506ad7a56995cd8482033184e97fadca17cc/onnxruntime-1.24.4-cp312-cp312-macosx_14_0_arm64.whl",
            sha256: "cad1c2b3f455c55678ab2a8caa51fb420c25e6e3cf10f4c23653cdabedc8de78",
        }),
        ("macos", "x86_64", _) => Some(RuntimeArtifactSpec {
            label: "onnxruntime 1.23.2 (macosx x86_64)",
            url: "https://files.pythonhosted.org/packages/91/9d/a81aafd899b900101988ead7fb14974c8a58695338ab6a0f3d6b0100f30b/onnxruntime-1.23.2-cp312-cp312-macosx_13_0_x86_64.whl",
            sha256: "218295a8acae83905f6f1aed8cacb8e3eb3bd7513a13fe4ba3b2664a19fc4a6b",
        }),
        _ => None,
    }
}

pub(crate) fn parse_setup_runtime_args(args: &[String]) -> Result<RuntimeSetupOptions> {
    let mut opts = RuntimeSetupOptions {
        force: false,
        cpu_only: false,
        url: None,
        sha256: None,
    };

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--force" => opts.force = true,
            "--cpu-only" => opts.cpu_only = true,
            "--url" => {
                let val = args
                    .get(i + 1)
                    .filter(|s| !s.starts_with("--"))
                    .context("Missing value for --url")?
                    .trim();
                if !(val.starts_with("https://") || val.starts_with("http://")) {
                    anyhow::bail!("Invalid --url '{}': must start with https:// or http://", val);
                }
                opts.url = Some(val.to_string());
                i += 1;
            }
            "--sha256" => {
                let norm = args
                    .get(i + 1)
                    .filter(|s| !s.starts_with("--"))
                    .context("Missing value for --sha256")?
                    .trim()
                    .to_ascii_lowercase();
                if norm.len() != 64 || !norm.bytes().all(|b| b.is_ascii_hexdigit()) {
                    anyhow::bail!(
                        "Invalid --sha256 '{}': expected 64 hexadecimal characters",
                        norm
                    );
                }
                opts.sha256 = Some(norm);
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }

    if opts.sha256.is_some() && opts.url.is_none() {
        anyhow::bail!("--sha256 requires --url <archive_url>");
    }
    Ok(opts)
}

fn target_lib_dir() -> Result<PathBuf> {
    let home = dirs::home_dir().context("Could not resolve home directory")?;
    Ok(home.join(".agent-guidance").join("lib"))
}

fn platform_primary_lib_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

fn resolve_runtime_source(opts: RuntimeSetupOptions) -> Result<(String, String, Option<String>)> {
    if let Some(custom_url) = opts.url {
        return Ok(("custom archive".to_string(), custom_url, opts.sha256));
    }
    let spec = pinned_runtime_spec(std::env::consts::OS, std::env::consts::ARCH, opts.cpu_only)
        .with_context(|| {
            format!(
                "No pre-pinned ONNX Runtime archive for {}/{}; pass --url <archive_url> --sha256 <hex>",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
    Ok((
        spec.label.to_string(),
        spec.url.to_string(),
        Some(spec.sha256.to_string()),
    ))
}

pub fn handle_setup_runtime(args: &[String]) -> Result<bool> {
    let opts = parse_setup_runtime_args(args)?;
    let lib_dir = target_lib_dir()?;
    let primary_dest = lib_dir.join(platform_primary_lib_name());

    if primary_dest.is_file() && !opts.force {
        println!(
            "[OK] ONNX Runtime already installed at {} (pass --force to reinstall).",
            primary_dest.display()
        );
        return Ok(true);
    }

    let (label, url, expected_sha256) = resolve_runtime_source(opts)?;
    let probe_primary = primary_dest.with_extension(format!("probe.{}", std::process::id()));
    let staged_dml_dest = lib_dir.join(format!("DirectML.dll.tmp.{}", std::process::id()));
    let dml_dest = lib_dir.join("DirectML.dll");

    let has_directml = stage_libs_from_archive(
        &label,
        &url,
        expected_sha256.as_deref(),
        &lib_dir,
        &probe_primary,
        &staged_dml_dest,
    )?;

    let mut promoted_dml_early = false;
    if has_directml && !dml_dest.exists() {
        promote_staged_lib(&staged_dml_dest, &dml_dest)?;
        promoted_dml_early = true;
    }

    println!("Probing ONNX Runtime C API compatibility...");
    let probe_ok = match ort::init_from(&probe_primary) {
        Ok(builder) => {
            let _ = builder.commit();
            ort::session::Session::builder()
                .map(|_| ())
                .map_err(|e| anyhow::anyhow!("Downloaded ONNX Runtime failed Session probe: {}", e))
        }
        Err(e) => Err(anyhow::anyhow!("Downloaded ONNX Runtime failed API probe: {}", e)),
    };
    if let Err(err) = probe_ok {
        let _ = fs::remove_file(&probe_primary);
        let _ = fs::remove_file(&staged_dml_dest);
        if promoted_dml_early {
            let _ = fs::remove_file(&dml_dest);
        }
        return Err(err);
    }

    promote_staged_lib(&probe_primary, &primary_dest)?;
    if has_directml && !promoted_dml_early {
        promote_staged_lib(&staged_dml_dest, &dml_dest)?;
    }

    let providers: Vec<&str> = resolve_provider_candidates()
        .into_iter()
        .map(|p| p.name())
        .collect();
    println!("[OK] Installed ONNX Runtime to {}", primary_dest.display());
    println!("     Provider chain: {}", providers.join(" -> "));
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_setup_runtime_args_and_archive_filename() {
        let valid_hex = "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let args = vec![
            "--setup-runtime".to_string(),
            "--force".to_string(),
            "--cpu-only".to_string(),
            "--url".to_string(),
            "https://example.com/ort.whl".to_string(),
            "--sha256".to_string(),
            valid_hex.to_string(),
        ];
        let parsed = parse_setup_runtime_args(&args).unwrap();
        assert!(parsed.force);
        assert!(parsed.cpu_only);
        assert_eq!(parsed.url.as_deref(), Some("https://example.com/ort.whl"));
        assert_eq!(parsed.sha256.as_deref(), Some(valid_hex.to_ascii_lowercase().as_str()));

        let bad_sha = vec![
            "--url".to_string(),
            "https://example.com/ort.whl".to_string(),
            "--sha256".to_string(),
            "not-hex".to_string(),
        ];
        assert!(parse_setup_runtime_args(&bad_sha).is_err());
        assert!(parse_setup_runtime_args(&["--sha256".to_string(), valid_hex.to_string()]).is_err());

        for (url, expected) in [
            ("https://example.com/ort.tar.gz?token=123#frag", "runtime.tar.gz"),
            ("https://example.com/ort.TGZ?download=1", "runtime.tar.gz"),
            ("https://example.com/ort.whl?v=1", "runtime.whl"),
        ] {
            assert_eq!(archive_filename_for_url(url), expected, "url={url}");
        }
    }

    #[test]
    fn test_promote_verify_sha256_and_validate_extracted_tree() {
        let dir = std::env::temp_dir().join(format!("ag_runtime_fs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let sub = dir.join("capi");
        fs::create_dir_all(&sub).unwrap();

        let staged = dir.join("onnxruntime.probe.1");
        let dest = dir.join("onnxruntime.dll");
        fs::write(&dest, b"old-binary").unwrap();
        fs::write(&staged, b"new-binary").unwrap();
        promote_staged_lib(&staged, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new-binary");
        assert!(!staged.exists());

        let file = dir.join("sample.bin");
        fs::write(&file, b"agent-guidance-ort").unwrap();
        let expected = crate::catalog::checksum::compute_sha256(b"agent-guidance-ort");
        assert!(verify_sha256_file(&file, &expected).is_ok());
        assert!(verify_sha256_file(&file, "0000000000000000000000000000000000000000000000000000000000000000").is_err());

        let target = sub.join("onnxruntime.dll");
        fs::write(&target, b"dll").unwrap();
        assert!(validate_extracted_tree(&dir).is_ok());

        #[cfg(unix)]
        {
            let internal_link = sub.join("libonnxruntime.so");
            std::os::unix::fs::symlink("onnxruntime.dll", &internal_link).unwrap();
            assert!(validate_extracted_tree(&dir).is_ok());

            let link = sub.join("escape_link");
            std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
            assert!(validate_extracted_tree(&dir).is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }
}

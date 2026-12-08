use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::ml::embeddings::providers::resolve_provider_candidates;

const MAX_RUNTIME_ARCHIVE_BYTES: usize = 250 * 1024 * 1024;
const DOWNLOAD_TIMEOUT_SECS: u64 = 120;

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

pub(crate) fn verify_sha256_file(path: &Path, expected_hex: &str) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("Failed to open {:?}", path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let actual: String = digest.as_slice().iter().map(|b| format!("{:02x}", b)).collect();
    let expected_norm = expected_hex.trim().to_ascii_lowercase();
    if actual != expected_norm {
        anyhow::bail!(
            "SHA-256 verification failed for {:?}: expected {}, got {}",
            path,
            expected_norm,
            actual
        );
    }
    Ok(actual)
}

fn download_bounded(url: &str, dest_path: &Path) -> Result<()> {
    let agent = ureq::AgentBuilder::new()
        .timeout_read(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))
        .timeout_connect(Duration::from_secs(20))
        .build();
    let resp = agent
        .get(url)
        .call()
        .with_context(|| format!("Failed to download runtime archive from {}", url))?;
    if resp.status() >= 400 {
        anyhow::bail!("HTTP {} downloading {}", resp.status(), url);
    }

    let mut reader = resp.into_reader().take((MAX_RUNTIME_ARCHIVE_BYTES + 1) as u64);
    let mut out = File::create(dest_path)
        .with_context(|| format!("Failed to create staging archive {:?}", dest_path))?;
    let mut total: usize = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n;
        if total > MAX_RUNTIME_ARCHIVE_BYTES {
            anyhow::bail!(
                "Archive exceeded max allowed size of {} bytes",
                MAX_RUNTIME_ARCHIVE_BYTES
            );
        }
        out.write_all(&buf[..n])?;
    }
    out.flush()?;
    Ok(())
}

pub(crate) fn validate_extracted_tree(root: &Path) -> Result<()> {
    let canon_root = root
        .canonicalize()
        .with_context(|| format!("Failed to canonicalize staging root {:?}", root))?;
    validate_dir_recursive(&canon_root, root)
}

fn validate_dir_recursive(canon_root: &Path, dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        for comp in path.components() {
            if matches!(comp, Component::ParentDir) {
                anyhow::bail!("Refusing parent-dir component in archive: {:?}", path);
            }
        }
        if meta.file_type().is_symlink() {
            let canon = path
                .canonicalize()
                .with_context(|| format!("Refusing dangling symlink in archive: {:?}", path))?;
            if !canon.starts_with(canon_root) {
                anyhow::bail!("Refusing escaping symlink in extracted archive: {:?}", path);
            }
            if canon.is_dir() {
                anyhow::bail!("Refusing directory symlink in extracted archive: {:?}", path);
            }
            continue;
        }
        let canon = path.canonicalize()?;
        if !canon.starts_with(canon_root) {
            anyhow::bail!("Extracted path {:?} escapes staging root", path);
        }
        if meta.is_dir() {
            validate_dir_recursive(canon_root, &path)?;
        }
    }
    Ok(())
}

fn extract_archive(archive_path: &Path, staging_dir: &Path) -> Result<()> {
    let lower = archive_path.to_string_lossy().to_ascii_lowercase();
    let status = if cfg!(target_os = "windows") {
        Command::new("tar")
            .arg("-xf")
            .arg(archive_path)
            .arg("-C")
            .arg(staging_dir)
            .status()
            .context("Failed to execute 'tar' to extract runtime archive")?
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        Command::new("tar")
            .arg("-xzf")
            .arg(archive_path)
            .arg("-C")
            .arg(staging_dir)
            .status()
            .context("Failed to execute 'tar' to extract runtime archive")?
    } else {
        match Command::new("unzip")
            .arg("-q")
            .arg("-o")
            .arg(archive_path)
            .arg("-d")
            .arg(staging_dir)
            .status()
        {
            Ok(s) => s,
            Err(_) => Command::new("python3")
                .arg("-m")
                .arg("zipfile")
                .arg("-e")
                .arg(archive_path)
                .arg(staging_dir)
                .status()
                .context("Failed to execute 'unzip' or 'python3 -m zipfile' to extract archive")?,
        }
    };

    if !status.success() {
        anyhow::bail!("Archive extraction exited with status {}", status);
    }
    validate_extracted_tree(staging_dir)?;
    Ok(())
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        let meta = fs::symlink_metadata(&p)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files(&p, out)?;
        } else if meta.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

fn locate_staged_libs(staging_dir: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
    let mut files = Vec::new();
    collect_files(staging_dir, &mut files)?;

    let primary = if cfg!(target_os = "windows") {
        files
            .iter()
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("onnxruntime.dll"))
            })
            .cloned()
    } else if cfg!(target_os = "macos") {
        files
            .iter()
            .find(|p| {
                let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                n == "libonnxruntime.dylib"
                    || (n.starts_with("libonnxruntime.") && n.ends_with(".dylib"))
            })
            .cloned()
    } else {
        files
            .iter()
            .find(|p| {
                let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                n == "libonnxruntime.so" || n.starts_with("libonnxruntime.so.")
            })
            .cloned()
    };

    let primary = primary.context("Could not locate ONNX Runtime shared library in archive")?;
    let directml = if cfg!(target_os = "windows") {
        files
            .iter()
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("DirectML.dll"))
            })
            .cloned()
    } else {
        None
    };
    Ok((primary, directml))
}

fn promote_staged_lib(staged: &Path, dest: &Path) -> Result<()> {
    let old = dest.with_extension("old");
    let _ = fs::remove_file(&old);
    if dest.exists() && fs::remove_file(dest).is_err() {
        // Windows cannot unlink an in-use DLL, but renaming it out of the way on the same volume succeeds.
        if fs::rename(dest, &old).is_err() {
            let pid_old = dest.with_extension(format!("old.{}", std::process::id()));
            let _ = fs::rename(dest, &pid_old);
        }
    }
    fs::rename(staged, dest).with_context(|| format!("Failed to install {:?}", dest))?;
    Ok(())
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

fn archive_filename_for_url(url: &str) -> &'static str {
    let path_part = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    if path_part.ends_with(".tar.gz") || path_part.ends_with(".tgz") {
        "runtime.tar.gz"
    } else {
        "runtime.whl"
    }
}

fn stage_libs_from_archive(
    label: &str,
    url: &str,
    expected_sha256: Option<&str>,
    lib_dir: &Path,
    probe_primary: &Path,
    staged_dml_dest: &Path,
) -> Result<bool> {
    let staging_root = std::env::temp_dir().join(format!("ag_ort_setup_{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging_root);
    let extract_dir = staging_root.join("extracted");
    fs::create_dir_all(&extract_dir)?;

    let archive_path = staging_root.join(archive_filename_for_url(url));

    let stage_res = (|| -> Result<bool> {
        println!("Downloading {} ...", label);
        download_bounded(url, &archive_path)?;

        if let Some(expected) = expected_sha256 {
            println!("Verifying SHA-256 checksum...");
            verify_sha256_file(&archive_path, expected)?;
        } else {
            println!("[WARN] No --sha256 provided for custom --url; skipping checksum gate.");
        }

        println!("Extracting runtime archive...");
        extract_archive(&archive_path, &extract_dir)?;

        let (staged_primary, staged_directml) = locate_staged_libs(&extract_dir)?;
        fs::create_dir_all(lib_dir)?;
        fs::copy(&staged_primary, probe_primary)
            .with_context(|| format!("Failed to stage {:?} to {:?}", staged_primary, probe_primary))?;
        let has_directml = if let Some(ref dml_src) = staged_directml {
            fs::copy(dml_src, staged_dml_dest)
                .with_context(|| format!("Failed to stage {:?} to {:?}", dml_src, staged_dml_dest))?;
            true
        } else {
            false
        };
        Ok(has_directml)
    })();

    let _ = fs::remove_dir_all(&staging_root);
    if stage_res.is_err() {
        let _ = fs::remove_file(probe_primary);
        let _ = fs::remove_file(staged_dml_dest);
    }
    stage_res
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
    fn test_parse_setup_runtime_args() {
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

        // Reject malformed --sha256 before downloading
        let bad_sha = vec![
            "--url".to_string(),
            "https://example.com/ort.whl".to_string(),
            "--sha256".to_string(),
            "not-hex".to_string(),
        ];
        assert!(parse_setup_runtime_args(&bad_sha).is_err());

        // Reject orphan --sha256 without --url
        let orphan_sha = vec!["--sha256".to_string(), valid_hex.to_string()];
        assert!(parse_setup_runtime_args(&orphan_sha).is_err());
    }

    #[test]
    fn test_promote_staged_lib_replaces_existing_destination() {
        let dir = std::env::temp_dir().join(format!("ag_promote_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let staged = dir.join("onnxruntime.probe.1");
        let dest = dir.join("onnxruntime.dll");
        fs::write(&dest, b"old-binary").unwrap();
        fs::write(&staged, b"new-binary").unwrap();

        promote_staged_lib(&staged, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new-binary");
        assert!(!staged.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_verify_sha256_file_accepts_match_and_rejects_mismatch() {
        let dir = std::env::temp_dir().join(format!("ag_sha_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("sample.bin");
        fs::write(&file, b"agent-guidance-ort").unwrap();

        let expected = crate::catalog::checksum::compute_sha256(b"agent-guidance-ort");

        assert!(verify_sha256_file(&file, &expected).is_ok());
        assert!(verify_sha256_file(&file, "0000000000000000000000000000000000000000000000000000000000000000").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_validate_extracted_tree_accepts_normal_and_rejects_symlink() {
        let dir = std::env::temp_dir().join(format!("ag_tree_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let sub = dir.join("capi");
        fs::create_dir_all(&sub).unwrap();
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

    #[test]
    fn test_archive_filename_for_url_ignores_query_and_fragment() {
        assert_eq!(
            archive_filename_for_url("https://example.com/ort.tar.gz?token=123#frag"),
            "runtime.tar.gz"
        );
        assert_eq!(
            archive_filename_for_url("https://example.com/ort.TGZ?download=1"),
            "runtime.tar.gz"
        );
        assert_eq!(
            archive_filename_for_url("https://example.com/ort.whl?v=1"),
            "runtime.whl"
        );
    }
}

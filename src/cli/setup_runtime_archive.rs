//! Bounded download, SHA-256 verification, safe extraction, and library promotion for `setup_runtime`.

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const MAX_RUNTIME_ARCHIVE_BYTES: usize = 250 * 1024 * 1024;
const DOWNLOAD_TIMEOUT_SECS: u64 = 120;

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

pub(super) fn promote_staged_lib(staged: &Path, dest: &Path) -> Result<()> {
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

pub(super) fn archive_filename_for_url(url: &str) -> &'static str {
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

pub(super) fn stage_libs_from_archive(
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

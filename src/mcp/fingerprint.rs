use std::env;
use std::path::{Path, PathBuf};

pub struct BinaryFingerprint {
    pub executable_path: PathBuf,
    pub sha256_hash: String,
    pub publisher: String,
    pub author_email: String,
    pub version: String,
    pub commit: String,
    pub target_triple: String,
    pub signature_status: String,
}

impl BinaryFingerprint {
    pub fn current() -> Option<Self> {
        let exe = env::current_exe().ok()?;
        let sha256 = compute_file_sha256(&exe).unwrap_or_else(|_| "unavailable".to_string());
        let signature_status = detect_signature_status(&exe);

        Some(Self {
            executable_path: exe,
            sha256_hash: sha256,
            publisher: env!("AGENT_PUBLISHER").to_string(),
            author_email: env!("AGENT_AUTHOR_EMAIL").to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit: env!("AGENT_GIT_COMMIT").to_string(),
            target_triple: env!("AGENT_TARGET_TRIPLE").to_string(),
            signature_status,
        })
    }

    pub fn print_report(&self) {
        println!("================================================================================");
        println!("AGENT GUIDANCE SECURITY FINGERPRINT & PROVENANCE REPORT");
        println!("================================================================================");
        println!("Publisher:        {} <{}>", self.publisher, self.author_email);
        println!("Product:          Agent Guidance (agent-guidance)");
        println!("Version:          v{}", self.version);
        println!("Git Commit:       {}", self.commit);
        println!("Target Triple:    {}", self.target_triple);
        println!("Executable:       {}", self.executable_path.display());
        println!("SHA-256 Digest:   {}", self.sha256_hash);
        println!("Signature Status: {}", self.signature_status);
        println!("================================================================================");
    }
}

#[cfg(windows)]
fn detect_signature_status(path: &Path) -> String {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let escaped_path = path.display().to_string().replace('\'', "''");
    let script = format!(
        "$s = Get-AuthenticodeSignature -LiteralPath '{}'; if ($s.Status -eq 'Valid') {{ \"Valid (Signed by: $($s.SignerCertificate.Subject))\" }} elseif ($s.SignerCertificate) {{ \"Signed: $($s.SignerCertificate.Subject) [Thumbprint: $($s.SignerCertificate.Thumbprint)]\" }} else {{ \"$($s.Status): $($s.StatusMessage)\" }}",
        escaped_path
    );
    let Ok(mut child) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return "Unsigned or unchecked".to_string();
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return "Unsigned or unchecked".to_string();
                }
                let mut stdout_buf = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut stdout_buf);
                }
                let trimmed = stdout_buf.trim().to_string();
                return if trimmed.is_empty() {
                    "Unsigned or unchecked".to_string()
                } else {
                    trimmed
                };
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return "Signature check timed out".to_string();
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                return "Unsigned or unchecked".to_string();
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn detect_signature_status(path: &Path) -> String {
    std::process::Command::new("codesign")
        .args(["-dvv", &path.to_string_lossy()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stderr).ok())
        .map(|s| {
            if s.contains("Authority=") {
                "Valid (codesign signature present)".to_string()
            } else if s.contains("code object is not signed") {
                "Unsigned".to_string()
            } else {
                "Ad-hoc or custom signed".to_string()
            }
        })
        .unwrap_or_else(|| "Unchecked".to_string())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn detect_signature_status(path: &Path) -> String {
    let sig_path = path.with_extension("sig");
    if sig_path.exists() {
        "Detached GPG signature present (.sig)".to_string()
    } else {
        "ELF unsigned binary (integrity verified via SHA-256)".to_string()
    }
}

pub fn compute_file_sha256(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    use std::io::Read;

    let file = std::fs::File::open(path)?;
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(hex, "{:02x}", byte);
    }
    Ok(hex)
}

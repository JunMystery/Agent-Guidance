//! Hardware Execution Provider Detection and Configuration
//!
//! Provides opportunistic GPU acceleration via Microsoft DirectML (DirectX 12)
//! or NVIDIA CUDA, with zero-cost AVX2/SIMD CPU baseline fallback.

use anyhow::Result;
use std::path::PathBuf;
use tracing::info;

#[cfg(target_os = "windows")]
fn platform_ort_dylib_name() -> &'static str {
    "onnxruntime.dll"
}

#[cfg(target_os = "macos")]
fn platform_ort_dylib_name() -> &'static str {
    "libonnxruntime.dylib"
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn platform_ort_dylib_name() -> &'static str {
    "libonnxruntime.so"
}

/// Resolves an explicit or local ONNX Runtime shared library path without probing OS system dirs.
pub fn resolve_onnx_dylib_path_with_override(env_override: Option<&str>) -> Option<PathBuf> {
    if let Some(env_path) = env_override {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    let dylib = platform_ort_dylib_name();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let local = dir.join(dylib);
        if local.is_file() {
            return Some(local);
        }
    }

    if let Some(home) = dirs::home_dir() {
        let user_lib = home.join(".agent-guidance").join("lib").join(dylib);
        if user_lib.is_file() {
            return Some(user_lib);
        }
    }

    None
}

/// Resolves an explicit or local ONNX Runtime shared library path without probing OS system dirs.
pub fn resolve_onnx_dylib_path() -> Option<PathBuf> {
    let env_path = std::env::var("ORT_DYLIB_PATH").ok();
    resolve_onnx_dylib_path_with_override(env_path.as_deref())
}

static ORT_READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Ensures a compatible ONNX Runtime is available before creating sessions.
/// Probes safely via `ort::init_from` (returns `Result`, never panics/poisons `G_ENV`).
/// On Windows, avoids probing `C:\Windows\System32\onnxruntime.dll` (inbox v1.17 fails ORT v1.22+ API check).
pub fn ensure_onnx_runtime_ready() -> bool {
    *ORT_READY.get_or_init(|| {
        if let Some(path) = resolve_onnx_dylib_path() {
            return match ort::init_from(&path) {
                Ok(builder) => {
                    let _ = builder.commit();
                    ort::session::Session::builder().is_ok()
                }
                Err(e) => {
                    tracing::warn!(
                        "ONNX Runtime dylib at {:?} failed to load ({}); falling back to Candle BERT",
                        path,
                        e
                    );
                    false
                }
            };
        }

        #[cfg(target_os = "windows")]
        {
            false
        }

        #[cfg(not(target_os = "windows"))]
        {
            match ort::init_from(platform_ort_dylib_name()) {
                Ok(builder) => {
                    let _ = builder.commit();
                    ort::session::Session::builder().is_ok()
                }
                Err(_) => false,
            }
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionProvider {
    DirectML { device_id: i32 },
    Cuda { device_id: i32 },
    Cpu,
}

impl ExecutionProvider {
    pub fn name(&self) -> &'static str {
        match self {
            Self::DirectML { .. } => "Microsoft DirectML",
            Self::Cuda { .. } => "NVIDIA CUDA",
            Self::Cpu => "CPU (AVX2/SIMD Baseline)",
        }
    }

    pub fn is_gpu(&self) -> bool {
        matches!(self, Self::DirectML { .. } | Self::Cuda { .. })
    }

    pub fn is_compiled(self) -> bool {
        match self {
            Self::Cpu => true,
            Self::Cuda { .. } => cfg!(any(feature = "cuda", feature = "onnx-cuda")),
            Self::DirectML { .. } => cfg!(feature = "directml"),
        }
    }
}

/// Resolves an ordered VGA/VRAM-first ONNX provider fallback chain for a device override string.
pub fn resolve_provider_candidates_for_override(raw_override: &str) -> Vec<ExecutionProvider> {
    let env_override = raw_override.trim().to_lowercase();

    if env_override == "cpu" {
        return vec![ExecutionProvider::Cpu];
    }

    if env_override == "cuda" {
        let cuda = ExecutionProvider::Cuda { device_id: 0 };
        if cuda.is_compiled() {
            return vec![cuda, ExecutionProvider::Cpu];
        }
        tracing::warn!(
            "AGENT_GUIDANCE_DEVICE=cuda requested, but binary was built without CUDA/onnx-cuda support; falling back to CPU (RAM)"
        );
        return vec![ExecutionProvider::Cpu];
    }

    if env_override == "directml" || env_override == "dml" {
        let dml = ExecutionProvider::DirectML { device_id: 0 };
        if dml.is_compiled() {
            return vec![dml, ExecutionProvider::Cpu];
        }
        tracing::warn!(
            "AGENT_GUIDANCE_DEVICE=directml requested, but binary was built without DirectML support; falling back to CPU (RAM)"
        );
        return vec![ExecutionProvider::Cpu];
    }

    let mut candidates = Vec::with_capacity(3);
    #[cfg(any(feature = "cuda", feature = "onnx-cuda"))]
    {
        candidates.push(ExecutionProvider::Cuda { device_id: 0 });
    }
    #[cfg(feature = "directml")]
    {
        candidates.push(ExecutionProvider::DirectML { device_id: 0 });
    }
    candidates.push(ExecutionProvider::Cpu);
    candidates
}

/// Resolves the ordered ONNX provider fallback chain respecting `AGENT_GUIDANCE_DEVICE`.
pub fn resolve_provider_candidates() -> Vec<ExecutionProvider> {
    let env_override = std::env::var("AGENT_GUIDANCE_DEVICE").unwrap_or_else(|_| "auto".to_string());
    resolve_provider_candidates_for_override(&env_override)
}

/// Detects the primary execution provider respecting compiled hardware features
/// and `AGENT_GUIDANCE_DEVICE` environment overrides.
#[cfg(test)]
pub fn detect_optimal_provider() -> (ExecutionProvider, &'static str) {
    let candidates = resolve_provider_candidates();
    let primary = candidates.into_iter().next().unwrap_or(ExecutionProvider::Cpu);
    match primary {
        ExecutionProvider::Cuda { .. } => {
            info!("Opportunistic ONNX Acceleration: NVIDIA CUDA prioritized (Device 0)");
        }
        ExecutionProvider::DirectML { .. } => {
            info!("Opportunistic ONNX Acceleration: Microsoft DirectML prioritized (Device 0)");
        }
        ExecutionProvider::Cpu => {
            info!("ONNX execution provider initialized on CPU baseline");
        }
    }
    (primary, primary.name())
}

/// Resolves ONNX intra-op worker threads from an override string or logical core count.
pub fn resolve_onnx_intra_threads_for_override(
    env_override: Option<&str>,
    logical_cores: usize,
) -> usize {
    if let Some(raw) = env_override
        && let Ok(parsed) = raw.trim().parse::<usize>()
    {
        return parsed.clamp(1, 32);
    }
    (logical_cores / 2).clamp(2, 8)
}

/// Resolves adaptive ONNX intra-op threads respecting `AGENT_GUIDANCE_ONNX_THREADS`.
pub fn resolve_onnx_intra_threads() -> usize {
    let env_override = std::env::var("AGENT_GUIDANCE_ONNX_THREADS").ok();
    let logical_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    resolve_onnx_intra_threads_for_override(env_override.as_deref(), logical_cores)
}

/// Configures session builder with GraphOptimizationLevel::Level3 and execution provider.
pub fn configure_session_builder(
    builder: ort::session::builder::SessionBuilder,
    provider: ExecutionProvider,
) -> Result<ort::session::builder::SessionBuilder> {
    #[allow(unused_mut)]
    let mut b = builder
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
        .map_err(|e| anyhow::anyhow!("Failed to set ONNX optimization level: {}", e))?
        .with_intra_threads(resolve_onnx_intra_threads())
        .map_err(|e| anyhow::anyhow!("Failed to configure ONNX worker threads: {}", e))?;

    match provider {
        ExecutionProvider::DirectML { device_id: _id } => {
            #[cfg(feature = "directml")]
            {
                b = b
                    .with_execution_providers([ort::ep::DirectML::default().build()])
                    .map_err(|e| anyhow::anyhow!("DirectML provider registration failed: {}", e))?;
                info!("Registered DirectML Execution Provider (Device {})", _id);
            }
            #[cfg(not(feature = "directml"))]
            {
                anyhow::bail!("DirectML feature not enabled in this build");
            }
        }
        ExecutionProvider::Cuda { device_id: _id } => {
            #[cfg(any(feature = "cuda", feature = "onnx-cuda"))]
            {
                b = b
                    .with_execution_providers([ort::ep::CUDA::default().build()])
                    .map_err(|e| anyhow::anyhow!("CUDA provider registration failed: {}", e))?;
                info!("Registered CUDA Execution Provider (Device {})", _id);
            }
            #[cfg(not(any(feature = "cuda", feature = "onnx-cuda")))]
            {
                anyhow::bail!("CUDA feature not enabled in this build");
            }
        }
        ExecutionProvider::Cpu => {}
    }

    Ok(b)
}

/// Loads an ONNX model session trying VGA/VRAM providers first and falling back to CPU (RAM).
pub fn load_onnx_session_with_fallback(
    onnx_path: &std::path::Path,
) -> Result<(ort::session::Session, ExecutionProvider)> {
    if !ensure_onnx_runtime_ready() {
        anyhow::bail!("ONNX Runtime shared library is not available");
    }

    let candidates = resolve_provider_candidates();
    let mut gpu_failed = false;

    for provider in candidates {
        let attempt = (|| -> Result<ort::session::Session> {
            let builder = ort::session::Session::builder()
                .map_err(|e| anyhow::anyhow!("Session builder error: {}", e))?;
            let mut configured = configure_session_builder(builder, provider)?;
            configured
                .commit_from_file(onnx_path)
                .map_err(|e| anyhow::anyhow!("ONNX commit error ({:?}): {}", onnx_path, e))
        })();

        match attempt {
            Ok(session) => {
                if gpu_failed && !provider.is_gpu() {
                    info!(
                        "ONNX session loaded on {} (RAM fallback) after GPU init failure",
                        provider.name()
                    );
                }
                return Ok((session, provider));
            }
            Err(e) => {
                if provider.is_gpu() {
                    gpu_failed = true;
                    tracing::warn!(
                        "ONNX GPU provider {} failed for {:?} ({}); falling back to next provider",
                        provider.name(),
                        onnx_path,
                        e
                    );
                } else {
                    return Err(e);
                }
            }
        }
    }

    anyhow::bail!("No ONNX execution provider succeeded for {:?}", onnx_path)
}

#[cfg(test)]
mod tests {
    use super::resolve_onnx_intra_threads_for_override;

    #[test]
    fn test_resolve_onnx_intra_threads_for_override() {
        assert_eq!(resolve_onnx_intra_threads_for_override(None, 2), 2);
        assert_eq!(resolve_onnx_intra_threads_for_override(None, 8), 4);
        assert_eq!(resolve_onnx_intra_threads_for_override(None, 32), 8);
        assert_eq!(resolve_onnx_intra_threads_for_override(Some("0"), 16), 1);
        assert_eq!(resolve_onnx_intra_threads_for_override(Some("12"), 16), 12);
        assert_eq!(resolve_onnx_intra_threads_for_override(Some("99"), 16), 32);
        assert_eq!(resolve_onnx_intra_threads_for_override(Some("bad"), 12), 6);
    }

    #[test]
    fn test_execution_provider_names_omit_quantization_label() {
        let dml = super::ExecutionProvider::DirectML { device_id: 0 }.name();
        let cuda = super::ExecutionProvider::Cuda { device_id: 0 }.name();
        assert_eq!(dml, "Microsoft DirectML");
        assert_eq!(cuda, "NVIDIA CUDA");
        assert!(!dml.contains("Int8 Quantized") && !cuda.contains("Int8 Quantized"));
    }
}

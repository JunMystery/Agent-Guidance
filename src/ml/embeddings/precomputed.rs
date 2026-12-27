use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::catalog::store::{SkillItem, SkillSource};

pub const PRECOMPUTED_VECTORS: &[u8] = include_bytes!("../precomputed_vectors.bin");
pub const PRECOMPUTED_MANIFEST: &[u8] = include_bytes!("../precomputed_manifest.json");
static PASSAGE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn cache_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("ag_test_cache_{}", std::process::id()));
    }
    dirs::home_dir()
        .map(|h| h.join(".agent-guidance"))
        .unwrap_or_else(|| PathBuf::from(".agent-guidance"))
}

pub fn manifest_path() -> PathBuf {
    cache_dir().join("passage_manifest.json")
}

pub fn passage_vectors_path() -> PathBuf {
    cache_dir().join("passage_vectors.bin")
}

pub fn vectors_path() -> PathBuf {
    cache_dir().join("vectors.bin")
}

pub fn skills_bin_path() -> PathBuf {
    cache_dir().join("skills.bin")
}

pub(crate) fn atomic_write_bytes_result(path: &Path, data: &[u8]) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let seq = PASSAGE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), seq));
    if let Err(err) = std::fs::write(&tmp, data).and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

fn atomic_write_bytes(path: &Path, data: &[u8]) {
    let _ = atomic_write_bytes_result(path, data);
}

pub fn catalog_fingerprint(skills: &[SkillItem]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for skill in skills {
        skill.relative_path.hash(&mut hasher);
        skill.content.hash(&mut hasher);
    }
    hasher.finish()
}

pub(crate) fn is_manifest_model_compatible_for(
    manifest: &serde_json::Value,
    active_model_id: &str,
) -> bool {
    match manifest.get("model").and_then(|v| v.as_str()) {
        Some(m) => {
            m == active_model_id
                || (active_model_id == super::model::DEFAULT_EMBEDDING_MODEL_ID
                    && m == super::model::DEFAULT_EMBEDDING_HF_REPO)
        }
        None => active_model_id == super::model::DEFAULT_EMBEDDING_MODEL_ID,
    }
}

pub fn load_precomputed_map_for_model(
    active_model_id: &str,
) -> Option<(usize, std::collections::HashMap<String, Vec<f32>>)> {
    if PRECOMPUTED_VECTORS.is_empty() || PRECOMPUTED_MANIFEST.is_empty() {
        return None;
    }

    let manifest: serde_json::Value = serde_json::from_slice(PRECOMPUTED_MANIFEST).ok()?;
    if !is_manifest_model_compatible_for(&manifest, active_model_id) {
        return None;
    }
    let data = PRECOMPUTED_VECTORS;
    if data.len() < 8 {
        return None;
    }

    let count = u32::from_le_bytes(data[0..4].try_into().ok()?) as usize;
    let dim = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    let expected_len = count.checked_mul(dim)?.checked_mul(4)?.checked_add(8)?;
    if data.len() != expected_len {
        return None;
    }

    let manifest_skills = manifest.get("skills")?.as_array()?;
    let mut name_to_vec = std::collections::HashMap::with_capacity(count);
    let mut offset = 8;
    for i in 0..count {
        let mut vec = Vec::with_capacity(dim);
        for _ in 0..dim {
            let mut bytes = [0u8; 4];
            bytes.copy_from_slice(&data[offset..offset + 4]);
            vec.push(f32::from_le_bytes(bytes));
            offset += 4;
        }
        if let Some(skill_name) = manifest_skills.get(i).and_then(|s| s.get("name")).and_then(|n| n.as_str()) {
            name_to_vec.insert(skill_name.to_lowercase(), vec);
        }
    }

    Some((dim, name_to_vec))
}

pub(crate) fn lookup_precomputed_vector<'a>(
    name_to_vec: &'a std::collections::HashMap<String, Vec<f32>>,
    skill: &SkillItem,
) -> Option<&'a Vec<f32>> {
    name_to_vec
        .get(&skill.name.to_lowercase())
        .or_else(|| name_to_vec.get(&skill.to_semantic_doc().name.to_lowercase()))
}

pub fn load_precomputed_cache(skills: &[SkillItem]) -> Option<Vec<Vec<f32>>> {
    load_precomputed_cache_for_model(skills, super::model::DEFAULT_EMBEDDING_MODEL_ID)
}

pub fn load_precomputed_cache_for_model(
    skills: &[SkillItem],
    active_model_id: &str,
) -> Option<Vec<Vec<f32>>> {
    if PRECOMPUTED_VECTORS.is_empty() || PRECOMPUTED_MANIFEST.is_empty() {
        return None;
    }

    let manifest: serde_json::Value = serde_json::from_slice(PRECOMPUTED_MANIFEST).ok()?;
    if !is_manifest_model_compatible_for(&manifest, active_model_id) {
        return None;
    }
    let data = PRECOMPUTED_VECTORS;
    if data.len() < 8 {
        return None;
    }

    let count = u32::from_le_bytes(data[0..4].try_into().ok()?) as usize;
    let dim = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    let expected_len = count.checked_mul(dim)?.checked_mul(4)?.checked_add(8)?;
    if data.len() != expected_len {
        return None;
    }

    let manifest_fp = manifest.get("catalog_fingerprint").and_then(|v| v.as_u64());
    let current_fp = catalog_fingerprint(skills);

    // Fast path: exact match in length and catalog fingerprint
    if count == skills.len() && manifest_fp == Some(current_fp) {
        let mut vectors = Vec::with_capacity(count);
        let mut offset = 8;
        for _ in 0..count {
            let mut vec = Vec::with_capacity(dim);
            for _ in 0..dim {
                let mut bytes = [0u8; 4];
                bytes.copy_from_slice(&data[offset..offset + 4]);
                vec.push(f32::from_le_bytes(bytes));
                offset += 4;
            }
            vectors.push(vec);
        }
        return Some(vectors);
    }

    // Align by name only when every skill is an unmodified embedded skill; modified staged/workspace skills must re-embed.
    if !skills.iter().all(|s| matches!(s.source, SkillSource::Embedded)) {
        return None;
    }
    let (_, name_to_vec) = load_precomputed_map_for_model(active_model_id)?;
    let mut aligned_vectors = Vec::with_capacity(skills.len());
    for skill in skills {
        let vec = lookup_precomputed_vector(&name_to_vec, skill)?;
        aligned_vectors.push(vec.clone());
    }

    Some(aligned_vectors)
}

pub use super::precomputed_gen::{generate_manifest_only, generate_precomputed_cache};

pub fn save_passage_cache(vectors: &[Vec<f32>], skills: &[SkillItem]) {
    if vectors.is_empty() {
        return;
    }

    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);

    let fp = catalog_fingerprint(skills);
    let skills_metadata: Vec<serde_json::Value> = skills
        .iter()
        .map(|c| {
            let doc = c.to_semantic_doc();
            serde_json::json!({
                "name": doc.name,
                "title": doc.title,
                "intent": doc.intent,
                "micro_rules": doc.micro_rules,
                "action_triggers": doc.action_triggers,
                "file_patterns": doc.file_patterns,
                "applicable_phases": doc.applicable_phases,
            })
        })
        .collect();

    let manifest = serde_json::json!({
        "catalog_fingerprint": fp,
        "count": skills.len(),
        "model": super::model::DEFAULT_EMBEDDING_MODEL_ID,
        "created_at": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        "skills": skills_metadata,
    });

    if let Ok(manifest_str) = serde_json::to_string(&manifest) {
        atomic_write_bytes(&manifest_path(), manifest_str.as_bytes());
    }

    let vb = super::binary_format::VectorBinary::new(vectors.to_vec());
    atomic_write_bytes(&passage_vectors_path(), &vb.serialize());
}

pub fn load_passage_cache(skills: &[SkillItem]) -> Option<Vec<Vec<f32>>> {
    let manifest_str = std::fs::read_to_string(manifest_path()).ok()?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest_str).ok()?;
    let cached_model = manifest.get("model").and_then(|v| v.as_str())?;
    if cached_model != super::model::DEFAULT_EMBEDDING_MODEL_ID {
        return None;
    }
    let cached_fp = manifest.get("catalog_fingerprint")?.as_u64()?;
    let current_fp = catalog_fingerprint(skills);
    if cached_fp != current_fp {
        return None;
    }

    let data = std::fs::read(passage_vectors_path()).ok()?;
    if let Ok(vb) = super::binary_format::VectorBinary::deserialize(&data)
        && vb.count as usize == skills.len()
    {
        return Some(vb.vectors);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_precomputed_override_rejected_and_frontmatter_alignment() {
        let modified = SkillItem {
            name: "rust-patterns".to_string(),
            relative_path: "rust-patterns/SKILL.md".to_string(),
            source: SkillSource::LocalWorkspace("staging".to_string()),
            content: "# Custom modified skill".to_string(),
        };
        assert!(load_precomputed_cache(&[modified]).is_none());

        let skills: Vec<SkillItem> = crate::catalog::store::list_embedded_skills()
            .iter()
            .filter_map(|path| {
                crate::catalog::store::get_embedded_skill(path).map(|content| SkillItem {
                    name: path.split('/').next().unwrap_or(path).to_string(),
                    relative_path: path.clone(),
                    source: SkillSource::Embedded,
                    content: format!("{}\n", content.replace("\r\n", "\n")),
                })
            })
            .collect();
        let vectors = load_precomputed_cache(&skills)
            .expect("Embedded catalog with different line endings/fingerprint must align by frontmatter or directory name");
        assert_eq!(vectors.len(), skills.len());
        assert!(
            load_precomputed_cache_for_model(&skills, super::super::model::LEGACY_ARCTIC_MODEL_ID)
                .is_none(),
            "768-dim Jina precomputed cache must not load for legacy 384-dim Arctic model"
        );
    }
}

use std::collections::{HashMap, HashSet};
use std::time::Instant;
use anyhow::Result;
use tracing::info;

use super::binary_format::{SkillRecord, SkillsBinary, VectorBinary};
use super::cache::cached_model;
use super::precomputed::{
    atomic_write_bytes_result, load_precomputed_cache, skills_bin_path, vectors_path,
};
use crate::catalog::checksum::{
    SkillManifestEntry, SkillsManifest, compute_catalog_hash, compute_sha256,
    detect_catalog_diff, load_manifest, save_manifest,
};
use crate::catalog::staging::{merge_with_precedence, scan_staging_skills};
use crate::catalog::store::{SkillItem, active_embedded_skills};
use crate::catalog::tombstone::load_tombstones;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CompilationStats {
    pub total_skills: usize,
    pub unchanged_skipped: usize,
    pub reindexed: usize,
    pub duration_ms: u128,
    pub catalog_hash: String,
}

fn select_skills_to_embed<'a>(
    skills: &'a [SkillItem],
    diff: &crate::catalog::checksum::CatalogDiff,
    cached_vectors: &HashMap<String, Vec<f32>>,
    has_prev_manifest: bool,
    force: bool,
) -> Vec<&'a SkillItem> {
    if force {
        return skills.iter().collect();
    }
    if !has_prev_manifest {
        return skills
            .iter()
            .filter(|s| !cached_vectors.contains_key(&s.name.to_lowercase()))
            .collect();
    }
    let modified_names: HashSet<String> = diff
        .modified_or_new
        .iter()
        .map(|s| s.name.to_lowercase())
        .collect();
    skills
        .iter()
        .filter(|s| {
            let norm = s.name.to_lowercase();
            modified_names.contains(&norm) || !cached_vectors.contains_key(&norm)
        })
        .collect()
}

fn refresh_for_model_switch<'a>(
    skills: &'a [SkillItem],
    to_embed: Vec<&'a SkillItem>,
    cached_vectors: &mut HashMap<String, Vec<f32>>,
    active_model_id: &str,
    loaded_model_id: &str,
) -> Vec<&'a SkillItem> {
    if loaded_model_id != active_model_id {
        cached_vectors.clear();
        return skills.iter().collect();
    }
    to_embed
}

type AssembledCatalog = (Vec<SkillRecord>, Vec<Vec<f32>>, HashMap<String, SkillManifestEntry>);

fn assemble_final_catalog(
    skills: &[SkillItem],
    newly_embedded: &mut HashMap<String, Vec<f32>>,
    cached_vectors: &mut HashMap<String, Vec<f32>>,
    now_ts: u64,
) -> Result<AssembledCatalog> {
    let mut final_records = Vec::with_capacity(skills.len());
    let mut final_vectors = Vec::with_capacity(skills.len());
    let mut manifest_entries = HashMap::with_capacity(skills.len());
    let expected_dim = newly_embedded
        .values()
        .next()
        .or_else(|| cached_vectors.values().next())
        .map(|v| v.len());

    for skill in skills {
        let norm = skill.name.to_lowercase();
        let vec = newly_embedded
            .remove(&norm)
            .or_else(|| cached_vectors.remove(&norm))
            .ok_or_else(|| anyhow::anyhow!("Missing embedding vector for skill '{}'", skill.name))?;
        if let Some(dim) = expected_dim
            && vec.len() != dim
        {
            anyhow::bail!(
                "Embedding dimension mismatch for skill '{}': expected {}, got {}",
                skill.name,
                dim,
                vec.len()
            );
        }

        final_vectors.push(vec);
        final_records.push(SkillRecord {
            name: skill.name.clone(),
            relative_path: skill.relative_path.clone(),
            content: skill.content.clone(),
        });

        let sha = compute_sha256(skill.content.as_bytes());
        let sec_count = skill.content.matches("\n## ").count() + 1;
        manifest_entries.insert(
            norm,
            SkillManifestEntry {
                name: skill.name.clone(),
                sha256: sha,
                section_count: sec_count,
                updated_at: now_ts,
            },
        );
    }

    Ok((final_records, final_vectors, manifest_entries))
}

pub fn compile_staging_to_binary(force: bool) -> Result<CompilationStats> {
    let start = Instant::now();
    let _ = crate::catalog::staging::ensure_staging_dir();
    let tombstones = load_tombstones();

    // 1. Gather embedded skills (filtered by tombstones)
    let embedded = active_embedded_skills(&tombstones);

    // 2. Gather staged skills & merge with precedence
    let staged = scan_staging_skills();
    let skills = merge_with_precedence(embedded, staged, &tombstones);

    let prev_manifest = if force { None } else { load_manifest() };
    let diff = detect_catalog_diff(&skills, prev_manifest.as_ref());

    // 3. Load existing vectors only when model matches and lengths align
    let active_model_id = super::cache::try_cached_model()
        .map(|m| m.model_id().to_string())
        .unwrap_or_else(|| super::model::DEFAULT_EMBEDDING_MODEL_ID.to_string());
    let prev_model_compatible = prev_manifest
        .as_ref()
        .is_some_and(|m| m.model.is_empty() || m.model == active_model_id);
    let mut cached_vectors: HashMap<String, Vec<f32>> = HashMap::new();
    if prev_model_compatible
        && let Ok(v_data) = std::fs::read(vectors_path())
        && let Ok(vb) = VectorBinary::deserialize(&v_data)
        && let Ok(s_data) = std::fs::read(skills_bin_path())
        && let Ok(sb) = SkillsBinary::deserialize(&s_data)
        && sb.skills.len() == vb.vectors.len()
    {
        for (skill, vec) in sb.skills.into_iter().zip(vb.vectors) {
            cached_vectors.insert(skill.name.to_lowercase(), vec);
        }
    }

    // Fallback to precomputed vectors if available (default model only)
    if cached_vectors.is_empty()
        && active_model_id == super::model::DEFAULT_EMBEDDING_MODEL_ID
        && let Some(vecs) = load_precomputed_cache(&skills)
    {
        for (skill, vec) in skills.iter().zip(vecs) {
            cached_vectors.insert(skill.name.to_lowercase(), vec);
        }
    }

    // 4. Check if reindexing is needed (always re-embed modified/new skills even if an older vector existed)
    let mut to_embed = select_skills_to_embed(
        &skills,
        &diff,
        &cached_vectors,
        prev_manifest.is_some(),
        force,
    );

    let mut newly_embedded: HashMap<String, Vec<f32>> = HashMap::new();
    let mut reindexed_count = to_embed.len();
    let mut final_model_id = active_model_id.clone();

    if !to_embed.is_empty() {
        let model = cached_model().map_err(|e| anyhow::anyhow!("Model load error: {}", e))?;
        final_model_id = model.model_id().to_string();
        to_embed = refresh_for_model_switch(
            &skills,
            to_embed,
            &mut cached_vectors,
            &active_model_id,
            &final_model_id,
        );
        reindexed_count = to_embed.len();
        info!("Embedding {} modified or new skills...", reindexed_count);
        let passages: Vec<String> = to_embed
            .iter()
            .map(|s| s.to_search_passage())
            .collect();
        let refs: Vec<&str> = passages.iter().map(|s| s.as_str()).collect();

        for (chunk_idx, chunk) in refs.chunks(32).enumerate() {
            let chunk_vecs = model.embed_batch(chunk, Some("passage"), 32)?;
            for (offset, vec) in chunk_vecs.into_iter().enumerate() {
                let skill_idx = chunk_idx * 32 + offset;
                let skill_name = &to_embed[skill_idx].name;
                newly_embedded.insert(skill_name.to_lowercase(), vec);
            }
            let done = ((chunk_idx + 1) * 32).min(reindexed_count);
            info!("Compiler embedded {}/{} skills...", done, reindexed_count);
        }
    }

    // 5. Assemble all final vectors in exact skill order (never emit silent zero vectors)
    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (final_records, final_vectors, manifest_entries) =
        assemble_final_catalog(&skills, &mut newly_embedded, &mut cached_vectors, now_ts)?;

    // 6. Atomically persist binary files (removes .tmp on write/rename error)
    let sb = SkillsBinary::new(final_records);
    let vb = VectorBinary::new(final_vectors);

    atomic_write_bytes_result(&skills_bin_path(), &sb.serialize())?;
    atomic_write_bytes_result(&vectors_path(), &vb.serialize())?;

    // 7. Update skills_manifest.json
    let entries_vec: Vec<_> = manifest_entries.values().cloned().collect();
    let cat_hash = compute_catalog_hash(&entries_vec);
    let manifest = SkillsManifest {
        catalog_hash: cat_hash.clone(),
        count: skills.len(),
        created_at: now_ts,
        model: final_model_id,
        skills: manifest_entries,
    };
    save_manifest(&manifest)?;

    let duration_ms = start.elapsed().as_millis();
    info!(
        "Binary compilation complete: {} total skills ({} reindexed, {} skipped) in {} ms. Catalog hash: {}",
        skills.len(),
        reindexed_count,
        diff.unchanged.len(),
        duration_ms,
        cat_hash
    );

    Ok(CompilationStats {
        total_skills: skills.len(),
        unchanged_skipped: skills.len().saturating_sub(reindexed_count),
        reindexed: reindexed_count,
        duration_ms,
        catalog_hash: cat_hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::checksum::CatalogDiff;
    use crate::catalog::store::SkillSource;

    #[test]
    fn test_modified_skill_reembedded_even_when_cached_vector_exists() {
        let skill = SkillItem {
            name: "edited-skill".to_string(),
            relative_path: "staging/edited-skill".to_string(),
            source: SkillSource::Embedded,
            content: "new updated content".to_string(),
        };
        let diff = CatalogDiff {
            modified_or_new: vec![skill.clone()],
            unchanged: vec![],
            deleted_slugs: vec![],
        };
        let mut cached = HashMap::new();
        cached.insert("edited-skill".to_string(), vec![0.1f32, 0.2]);

        let skills = [skill];
        let selected = select_skills_to_embed(&skills, &diff, &cached, true, false);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].name, "edited-skill");

        let selected_first_compile = select_skills_to_embed(&skills, &diff, &cached, false, false);
        assert!(selected_first_compile.is_empty());
    }

    #[test]
    fn test_assemble_final_catalog_rejects_missing_and_dim_mismatch() {
        let skills = vec![
            SkillItem { name: "s1".into(), relative_path: "s1/SKILL.md".into(), source: SkillSource::Embedded, content: "# s1".into() },
            SkillItem { name: "s2".into(), relative_path: "s2/SKILL.md".into(), source: SkillSource::Embedded, content: "# s2".into() },
        ];
        let mut newly = HashMap::new();
        newly.insert("s1".to_string(), vec![1.0, 0.0]);
        let mut cached = HashMap::new();
        let err_missing = assemble_final_catalog(&skills, &mut newly, &mut cached, 1).unwrap_err();
        assert!(err_missing.to_string().contains("Missing embedding vector"), "got: {err_missing}");

        let mut newly2 = HashMap::new();
        newly2.insert("s1".to_string(), vec![1.0, 0.0]);
        let mut cached2 = HashMap::new();
        cached2.insert("s2".to_string(), vec![1.0, 0.0, 0.0]);
        let err_dim = assemble_final_catalog(&skills, &mut newly2, &mut cached2, 1).unwrap_err();
        assert!(err_dim.to_string().contains("dimension mismatch"), "got: {err_dim}");
    }

    #[test]
    fn test_refresh_for_model_switch_reselects_all_skills() {
        let skills = vec![
            SkillItem { name: "s1".into(), relative_path: "s1/SKILL.md".into(), source: SkillSource::Embedded, content: "# s1".into() },
            SkillItem { name: "s2".into(), relative_path: "s2/SKILL.md".into(), source: SkillSource::Embedded, content: "# s2".into() },
        ];
        let mut cached = HashMap::new();
        cached.insert("s1".to_string(), vec![1.0, 0.0]);
        let same = refresh_for_model_switch(&skills, vec![&skills[1]], &mut cached, "model-a", "model-a");
        assert_eq!(same.len(), 1);
        assert_eq!(cached.len(), 1);

        let switched = refresh_for_model_switch(&skills, vec![&skills[1]], &mut cached, "model-a", "model-b");
        assert_eq!(switched.len(), 2);
        assert!(cached.is_empty());
    }
}

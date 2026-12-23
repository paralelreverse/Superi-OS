//! Reciprocal Rank Fusion (`k = 60.0`) merging FTS5 BM25 results with optional
//! Tier 2 `EmbeddingGemma 2` 256d vector similarity results.

use std::collections::HashMap;

pub const RRF_K: f64 = 60.0;

#[derive(Debug, Clone, PartialEq)]
pub struct FusedRank {
    pub file_id: i64,
    pub rrf_score: f64,
    pub confidence_pct: u8,
}

/// Merge ranked `file_id` lists from FTS5 BM25 and optional semantic vector search. `fts_weight` is less
/// than 1 when only some of the words were found.
pub fn fuse_rrf(fts_ranked: &[i64], vec_ranked: &[i64], fts_weight: f64) -> Vec<FusedRank> {
    let mut scores: HashMap<i64, f64> = HashMap::new();

    for (idx, &file_id) in fts_ranked.iter().enumerate() {
        let rank = (idx + 1) as f64;
        *scores.entry(file_id).or_insert(0.0) += fts_weight / (RRF_K + rank);
    }
    for (idx, &file_id) in vec_ranked.iter().enumerate() {
        let rank = (idx + 1) as f64;
        *scores.entry(file_id).or_insert(0.0) += 1.0 / (RRF_K + rank);
    }

    let max_possible = if vec_ranked.is_empty() {
        1.0 / (RRF_K + 1.0)
    } else {
        2.0 / (RRF_K + 1.0)
    };

    let mut out: Vec<FusedRank> = scores
        .into_iter()
        .map(|(file_id, rrf_score)| {
            let ratio = (rrf_score / max_possible).clamp(0.0, 1.0);
            let confidence_pct = (65.0 + ratio * 33.0).round() as u8;
            FusedRank {
                file_id,
                rrf_score,
                confidence_pct,
            }
        })
        .collect();

    out.sort_by(|a, b| {
        b.rrf_score
            .partial_cmp(&a.rrf_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.file_id.cmp(&b.file_id))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rrf_promotes_hits_present_in_both_fts_and_vector_lists() {
        let fts = vec![10, 20, 30];
        let vec = vec![20, 40, 10];
        let fused = fuse_rrf(&fts, &vec, 1.0);
        assert_eq!(fused[0].file_id, 20);
        assert!(fused[0].confidence_pct >= 90);
    }
}

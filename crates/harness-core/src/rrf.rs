use std::collections::HashMap;
use std::hash::Hash;

pub const RRF_K: f64 = 60.0;

/// Reciprocal Rank Fusion: score = Σ 1 / (RRF_K + rank), with 1-based ranks.
pub fn rrf_merge<T: Clone + Eq + Hash>(lists: &[Vec<T>], limit: usize) -> Vec<(T, f64)> {
    let mut scores: HashMap<T, f64> = HashMap::new();
    let mut order: Vec<T> = Vec::new();
    for list in lists {
        for (i, id) in list.iter().enumerate() {
            let score = scores.entry(id.clone()).or_insert_with(|| {
                order.push(id.clone());
                0.0
            });
            *score += 1.0 / (RRF_K + (i + 1) as f64);
        }
    }
    let mut merged: Vec<(T, f64)> = order
        .into_iter()
        .map(|id| {
            let s = scores[&id];
            (id, s)
        })
        .collect();
    // sort_by is stable, so equal scores keep first-appearance order.
    merged.sort_by(|a, b| b.1.total_cmp(&a.1));
    merged.truncate(limit);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_in_both_lists_rank_first() {
        let keyword = vec!["a", "b", "c"];
        let vector = vec!["c", "d", "a"];
        let merged: Vec<&str> = rrf_merge(&[keyword, vector], 10)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(merged[0], "a"); // 1/61 + 1/63
        assert_eq!(merged[1], "c"); // 1/63 + 1/61, tie broken by first appearance
        assert_eq!(merged.len(), 4);
    }

    #[test]
    fn score_uses_one_based_ranks_and_limit() {
        let merged = rrf_merge(&[vec![1, 2, 3]], 2);
        assert_eq!(merged.len(), 2);
        assert!((merged[0].1 - 1.0 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn empty_lists_give_empty_result() {
        assert!(rrf_merge::<u8>(&[vec![], vec![]], 10).is_empty());
    }
}

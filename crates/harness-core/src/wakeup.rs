use crate::types::MemoryType;

pub const WAKEUP_BUDGET: usize = 3_200;
pub const DESCRIPTION_CUT: usize = 140;
const GROUP_ORDER: [MemoryType; 4] = [
    MemoryType::Feedback,
    MemoryType::Project,
    MemoryType::Reference,
    MemoryType::User,
];
const FOOTER_RESERVE: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeupEntry {
    pub name: String,
    pub description: String,
    pub memory_type: MemoryType,
}

fn line(e: &WakeupEntry) -> String {
    let desc: String = if e.description.chars().count() > DESCRIPTION_CUT {
        e.description
            .chars()
            .take(DESCRIPTION_CUT)
            .collect::<String>()
            + "…"
    } else {
        e.description.clone()
    };
    format!("- {} — {}\n", e.name, desc)
}

fn len(s: &str) -> usize {
    s.chars().count()
}

pub fn pack_wakeup(
    header: &str,
    pinned: &[WakeupEntry],
    ranked: &[WakeupEntry],
    budget: usize,
) -> String {
    let mut out = format!("{header}\n");
    let mut omitted = 0usize;

    let pinned_cap = budget / 2;
    let mut pinned_block = String::new();
    for e in pinned {
        let l = line(e);
        let candidate = if pinned_block.is_empty() {
            format!("## Pinned\n{l}")
        } else {
            l
        };
        if len(&pinned_block) + len(&candidate) <= pinned_cap {
            pinned_block.push_str(&candidate);
        } else {
            omitted += 1;
        }
    }
    out.push_str(&pinned_block);

    // Choose ranked entries in rank order until the budget (minus a footer reserve) is spent,
    // then render the chosen ones grouped by type.
    let mut chosen: Vec<&WakeupEntry> = Vec::new();
    let mut used = len(&out);
    for e in ranked {
        let cost = len(&line(e))
            + if chosen.iter().any(|c| c.memory_type == e.memory_type) {
                0
            } else {
                16
            };
        if used + cost + FOOTER_RESERVE <= budget {
            used += cost;
            chosen.push(e);
        } else {
            omitted += 1;
        }
    }
    for t in GROUP_ORDER {
        let group: Vec<_> = chosen.iter().filter(|e| e.memory_type == t).collect();
        if !group.is_empty() {
            out.push_str(&format!("### {t}\n"));
            for e in group {
                out.push_str(&line(e));
            }
        }
    }
    if omitted > 0 {
        out.push_str(&format!("\n{omitted} more memories — use memory_search.\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, desc: &str, t: MemoryType) -> WakeupEntry {
        WakeupEntry {
            name: name.into(),
            description: desc.into(),
            memory_type: t,
        }
    }

    #[test]
    fn small_inputs_render_everything_grouped_by_type() {
        let pinned = vec![entry("pin-a", "pinned fact", MemoryType::Project)];
        let ranked = vec![
            entry("ref-1", "a pointer", MemoryType::Reference),
            entry("fb-1", "a correction", MemoryType::Feedback),
        ];
        let out = pack_wakeup("HEADER", &pinned, &ranked, WAKEUP_BUDGET);
        assert!(out.starts_with("HEADER\n"));
        assert!(out.contains("## Pinned\n- pin-a — pinned fact\n"));
        let fb = out.find("### feedback").unwrap();
        let rf = out.find("### reference").unwrap();
        assert!(fb < rf, "feedback group comes before reference");
        assert!(!out.contains("more memories"));
    }

    #[test]
    fn never_exceeds_budget_and_reports_the_rest() {
        let ranked: Vec<_> = (0..500)
            .map(|i| {
                entry(
                    &format!("memory-{i}"),
                    &"x".repeat(300),
                    MemoryType::Project,
                )
            })
            .collect();
        let out = pack_wakeup("HEADER", &[], &ranked, WAKEUP_BUDGET);
        assert!(
            out.chars().count() <= WAKEUP_BUDGET,
            "len {}",
            out.chars().count()
        );
        assert!(out.contains("more memories — use memory_search"));
    }

    #[test]
    fn pinned_uses_at_most_half_the_budget() {
        let pinned: Vec<_> = (0..200)
            .map(|i| entry(&format!("pin-{i}"), "pinned", MemoryType::Project))
            .collect();
        let ranked = vec![entry("recent", "still shown", MemoryType::Feedback)];
        let out = pack_wakeup("H", &pinned, &ranked, WAKEUP_BUDGET);
        assert!(
            out.contains("- recent — still shown"),
            "ranked entries are not starved by pins"
        );
        let pinned_part = &out[..out.find("### feedback").unwrap()];
        assert!(pinned_part.chars().count() <= WAKEUP_BUDGET / 2 + 2);
    }

    #[test]
    fn long_descriptions_are_cut() {
        let ranked = vec![entry("long", &"y".repeat(500), MemoryType::Project)];
        let out = pack_wakeup("H", &[], &ranked, WAKEUP_BUDGET);
        let line = out.lines().find(|l| l.starts_with("- long")).unwrap();
        assert!(line.ends_with('…'));
        assert!(line.chars().count() <= "- long — ".chars().count() + DESCRIPTION_CUT + 1);
    }
}

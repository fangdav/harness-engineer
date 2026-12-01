use crate::daemon::queue::QueueItem;
use chrono::{DateTime, Duration, Utc};

/// Due items for one project, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub project: String,
    pub items: Vec<QueueItem>,
}

/// Pure: which items are due at `now`, grouped by project. Projects are ordered by their oldest item.
pub fn due_batches(
    mut items: Vec<QueueItem>,
    now: DateTime<Utc>,
    debounce_secs: i64,
) -> Vec<Batch> {
    items.retain(|i| {
        i.enqueued_at + Duration::seconds(debounce_secs) <= now
            && i.not_before.is_none_or(|t| t <= now)
    });
    items.sort_by_key(|i| i.enqueued_at);
    let mut batches: Vec<Batch> = Vec::new();
    for item in items {
        match batches.iter_mut().find(|b| b.project == item.project) {
            Some(batch) => batch.items.push(item),
            None => batches.push(Batch {
                project: item.project.clone(),
                items: vec![item],
            }),
        }
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn item(id: &str, project: &str, enqueued_at: &str) -> QueueItem {
        QueueItem {
            session_id: id.into(),
            transcript_path: format!("/tmp/{id}.jsonl").into(),
            cwd: "/tmp/acme-shop".into(),
            project: project.into(),
            enqueued_at: at(enqueued_at),
            attempts: 0,
            not_before: None,
        }
    }

    #[test]
    fn an_item_is_due_ten_quiet_minutes_after_its_last_turn() {
        let items = vec![item("a", "acme-shop", "2026-12-02T10:00:00Z")];
        assert!(due_batches(items.clone(), at("2026-12-02T10:09:59Z"), 600).is_empty());
        assert_eq!(due_batches(items, at("2026-12-02T10:10:00Z"), 600).len(), 1);
    }

    #[test]
    fn due_items_are_grouped_by_project_oldest_first() {
        let items = vec![
            item("c", "acme-shop", "2026-12-02T09:30:00Z"),
            item("b", "other-repo", "2026-12-02T09:00:00Z"),
            item("a", "acme-shop", "2026-12-02T09:10:00Z"),
        ];
        let got = due_batches(items, at("2026-12-02T12:00:00Z"), 600);
        let shape: Vec<(&str, Vec<&str>)> = got
            .iter()
            .map(|b| {
                (
                    b.project.as_str(),
                    b.items.iter().map(|i| i.session_id.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            vec![("other-repo", vec!["b"]), ("acme-shop", vec!["a", "c"])]
        );
    }

    #[test]
    fn a_backed_off_item_waits_for_not_before() {
        let mut it = item("a", "acme-shop", "2026-12-02T09:00:00Z");
        it.not_before = Some(at("2026-12-02T13:00:00Z"));
        assert!(due_batches(vec![it.clone()], at("2026-12-02T12:59:59Z"), 600).is_empty());
        assert_eq!(
            due_batches(vec![it], at("2026-12-02T13:00:00Z"), 600).len(),
            1
        );
    }
}

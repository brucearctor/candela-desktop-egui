//! Searching, filtering and sorting the trace table.
//!
//! Pure so the table's behaviour is testable without a window: the same
//! predicate decides what a reader sees and what a test asserts.

use super::usage::{SpanRecord, SpanStatus};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortColumn {
    Model,
    Tokens,
    Cost,
    Latency,
    #[default]
    Time,
}

impl SortColumn {
    pub fn label(self) -> &'static str {
        match self {
            Self::Time => "Time",
            Self::Model => "Model",
            Self::Tokens => "Tokens",
            Self::Cost => "Cost",
            Self::Latency => "Latency",
        }
    }
}

/// What the reader has narrowed the table to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Free text over model, provider, name, span id and trace id.
    pub query: String,
    pub model: Option<String>,
    pub status: Option<SpanStatus>,
}

impl Filter {
    pub fn is_narrowed(&self) -> bool {
        !self.query.trim().is_empty() || self.model.is_some() || self.status.is_some()
    }

    fn matches(&self, span: &SpanRecord) -> bool {
        if let Some(model) = &self.model
            && &span.model != model
        {
            return false;
        }

        if let Some(status) = self.status
            && span.status != status
        {
            return false;
        }

        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }

        [
            span.model.as_str(),
            span.provider.as_str(),
            span.name.as_str(),
            span.span_id.as_str(),
            span.trace_id.as_str(),
        ]
        .iter()
        .any(|field| field.to_lowercase().contains(&query))
    }
}

/// Applies the filter, then the sort.
///
/// Ties break on timestamp descending so rows never reorder on their own as the
/// user toggles a column: a table that shuffles identical values looks broken.
pub fn apply(
    spans: &[SpanRecord],
    filter: &Filter,
    sort: SortColumn,
    descending: bool,
) -> Vec<SpanRecord> {
    let mut rows: Vec<SpanRecord> = spans
        .iter()
        .filter(|span| filter.matches(span))
        .cloned()
        .collect();

    rows.sort_by(|a, b| {
        let order = match sort {
            SortColumn::Time => a.timestamp.cmp(&b.timestamp),
            SortColumn::Model => a.model.cmp(&b.model),
            SortColumn::Tokens => a.total_tokens.cmp(&b.total_tokens),
            SortColumn::Cost => a.cost_usd.total_cmp(&b.cost_usd),
            SortColumn::Latency => a.duration_ms.total_cmp(&b.duration_ms),
        };
        let order = if descending { order.reverse() } else { order };
        order.then_with(|| b.timestamp.cmp(&a.timestamp))
    });

    rows
}

/// Distinct model names, for the filter menu.
pub fn models(spans: &[SpanRecord]) -> Vec<String> {
    let mut out: Vec<String> = spans.iter().map(|span| span.model.clone()).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The statuses that actually appear, so the menu cannot offer an empty view.
pub fn statuses(spans: &[SpanRecord]) -> Vec<SpanStatus> {
    let mut out: Vec<SpanStatus> = spans.iter().map(|span| span.status).collect();
    out.sort_unstable_by_key(|status| *status as u8);
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;

    fn span(id: &str, model: &str, total: u64, cost: f64, latency: f64) -> SpanRecord {
        SpanRecord {
            span_id: id.into(),
            trace_id: format!("trace-{id}"),
            model: model.into(),
            provider: "anthropic".into(),
            input_tokens: total,
            output_tokens: 0,
            total_tokens: total,
            cost_usd: cost,
            duration_ms: latency,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            status: SpanStatus::Ok,
            timestamp: "2026-11-25T10:00:00Z".parse::<Timestamp>().unwrap(),
            name: "chat".into(),
            input_content: None,
            output_content: None,
        }
    }

    fn rows() -> Vec<SpanRecord> {
        vec![
            span("a", "claude-opus-4", 100, 0.5, 900.0),
            span("b", "gemini-2.5-pro", 300, 0.1, 100.0),
            span("c", "claude-opus-4", 200, 0.9, 5_000.0),
        ]
    }

    #[test]
    fn an_empty_filter_keeps_every_row() {
        let out = apply(&rows(), &Filter::default(), SortColumn::Time, false);
        assert_eq!(out.len(), 3);
        assert!(!Filter::default().is_narrowed());
    }

    #[test]
    fn the_query_matches_model_provider_name_and_ids() {
        let filter = Filter {
            query: "gemini".into(),
            ..Filter::default()
        };
        assert_eq!(apply(&rows(), &filter, SortColumn::Time, false).len(), 1);

        let by_id = Filter {
            query: "trace-c".into(),
            ..Filter::default()
        };
        assert_eq!(
            apply(&rows(), &by_id, SortColumn::Time, false)[0].span_id,
            "c"
        );

        let by_provider = Filter {
            query: "ANTHROPIC".into(),
            ..Filter::default()
        };
        assert_eq!(
            apply(&rows(), &by_provider, SortColumn::Time, false).len(),
            3
        );
    }

    #[test]
    fn a_model_filter_narrows_to_one_model() {
        let filter = Filter {
            model: Some("claude-opus-4".into()),
            ..Filter::default()
        };
        let out = apply(&rows(), &filter, SortColumn::Time, false);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|row| row.model == "claude-opus-4"));
    }

    #[test]
    fn sorting_respects_the_column_and_the_direction() {
        let ascending = apply(&rows(), &Filter::default(), SortColumn::Cost, false);
        assert_eq!(
            ascending
                .iter()
                .map(|r| r.span_id.as_str())
                .collect::<Vec<_>>(),
            ["b", "a", "c"]
        );

        let descending = apply(&rows(), &Filter::default(), SortColumn::Cost, true);
        assert_eq!(
            descending
                .iter()
                .map(|r| r.span_id.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
    }

    #[test]
    fn ties_break_on_newest_first() {
        let mut rows = rows();
        rows[0].timestamp = "2026-11-25T09:00:00Z".parse().unwrap();
        rows[1].timestamp = "2026-11-25T11:00:00Z".parse().unwrap();
        rows[2].timestamp = "2026-11-25T10:00:00Z".parse().unwrap();
        // All the same cost, so only the tie-break decides.
        for row in &mut rows {
            row.cost_usd = 1.0;
        }

        let out = apply(&rows, &Filter::default(), SortColumn::Cost, true);
        assert_eq!(
            out.iter().map(|r| r.span_id.as_str()).collect::<Vec<_>>(),
            ["b", "c", "a"]
        );
    }

    #[test]
    fn status_filter_uses_the_typed_status() {
        let mut rows = rows();
        rows[1].status = SpanStatus::Error;

        let filter = Filter {
            status: Some(SpanStatus::Error),
            ..Filter::default()
        };
        let out = apply(&rows, &filter, SortColumn::Time, false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].span_id, "b");
    }

    #[test]
    fn model_menu_lists_each_model_once_sorted() {
        assert_eq!(
            models(&rows()),
            ["claude-opus-4".to_owned(), "gemini-2.5-pro".to_owned()]
        );
    }

    #[test]
    fn status_menu_lists_only_statuses_present() {
        let mut rows = rows();
        rows[2].status = SpanStatus::Error;
        assert_eq!(statuses(&rows), [SpanStatus::Ok, SpanStatus::Error]);
    }
}

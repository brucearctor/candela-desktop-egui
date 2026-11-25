//! In-app span search.
//!
//! The Flutter app embedded the dashboard's own search page in a webview. This is
//! the native replacement: the same spans the table holds, ranked so the row a
//! reader is looking for appears first, with the field that matched named.

use super::usage::{SpanRecord, SpanStatus};

/// Which field satisfied the query. Shown on the row so a match on a trace id is
/// not mistaken for a match on the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchField {
    SpanId,
    TraceId,
    Model,
    Name,
    Provider,
}

impl MatchField {
    pub fn label(self) -> &'static str {
        match self {
            Self::SpanId => "span id",
            Self::TraceId => "trace id",
            Self::Model => "model",
            Self::Name => "name",
            Self::Provider => "provider",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub span: SpanRecord,
    pub matched: MatchField,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    /// Best first.
    pub hits: Vec<Hit>,
    /// Model name and hit count, most hits first.
    pub by_model: Vec<(String, usize)>,
    /// How many spans the query looked at, so a reader knows the scope.
    pub scanned: usize,
}

impl Results {
    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchQuery {
    pub text: String,
    pub status: Option<SpanStatus>,
}

impl SearchQuery {
    pub fn is_narrowed(&self) -> bool {
        !self.text.trim().is_empty() || self.status.is_some()
    }
}

/// Runs the query over a snapshot of spans.
///
/// Ranking, not filtering, is the point: an exact id match beats a model
/// substring, because someone pasting an id wants that row, not every row from
/// the same model.
pub fn search(spans: &[SpanRecord], query: &SearchQuery) -> Results {
    let needle = query.text.trim().to_lowercase();
    let mut hits: Vec<Hit> = Vec::new();

    for span in spans {
        if let Some(status) = query.status
            && span.status != status
        {
            continue;
        }

        if needle.is_empty() {
            hits.push(Hit {
                span: span.clone(),
                matched: MatchField::Model,
            });
            continue;
        }

        if let Some(field) = best_match(span, &needle) {
            hits.push(Hit {
                span: span.clone(),
                matched: field,
            });
        }
    }

    // Best field first, then newest. The sort is stable, so two rows with the
    // same field keep the snapshot's newest-first order.
    hits.sort_by(|a, b| {
        a.matched
            .cmp(&b.matched)
            .then_with(|| b.span.timestamp.cmp(&a.span.timestamp))
    });

    let mut counts: Vec<(String, usize)> = Vec::new();
    for hit in &hits {
        match counts
            .iter_mut()
            .find(|(model, _)| model == &hit.span.model)
        {
            Some((_, count)) => *count += 1,
            None => counts.push((hit.span.model.clone(), 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    Results {
        hits,
        by_model: counts,
        scanned: spans.len(),
    }
}

/// The highest-priority field this span matches.
fn best_match(span: &SpanRecord, needle: &str) -> Option<MatchField> {
    let contains = |value: &str| value.to_lowercase().contains(needle);

    if contains(&span.span_id) {
        return Some(MatchField::SpanId);
    }
    if contains(&span.trace_id) {
        return Some(MatchField::TraceId);
    }
    if contains(&span.model) {
        return Some(MatchField::Model);
    }
    if contains(&span.name) {
        return Some(MatchField::Name);
    }
    if contains(&span.provider) {
        return Some(MatchField::Provider);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;

    fn span(id: &str, model: &str, name: &str, at: &str) -> SpanRecord {
        SpanRecord {
            span_id: id.to_owned(),
            trace_id: format!("trace-{id}"),
            model: model.to_owned(),
            provider: "anthropic".to_owned(),
            input_tokens: 10,
            output_tokens: 5,
            total_tokens: 15,
            cost_usd: 0.01,
            duration_ms: 900.0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            status: SpanStatus::Ok,
            timestamp: at.parse::<Timestamp>().unwrap(),
            name: name.to_owned(),
            input_content: None,
            output_content: None,
        }
    }

    fn spans() -> Vec<SpanRecord> {
        vec![
            span(
                "abc123",
                "claude-opus-4",
                "messages.create",
                "2026-11-25T10:00:00Z",
            ),
            span(
                "def456",
                "gemini-2.5-pro",
                "generateContent",
                "2026-11-25T11:00:00Z",
            ),
            span(
                "ghi789",
                "claude-opus-4",
                "messages.create",
                "2026-11-25T09:00:00Z",
            ),
        ]
    }

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.to_owned(),
            status: None,
        }
    }

    #[test]
    fn an_empty_query_returns_everything_newest_first() {
        let results = search(&spans(), &query(""));
        assert_eq!(results.hits.len(), 3);
        assert_eq!(results.scanned, 3);
        assert_eq!(results.hits[0].span.span_id, "def456");
        assert!(!results.is_empty());
    }

    #[test]
    fn an_id_match_outranks_a_model_match() {
        // "def" is in span id def456; "gemini" is a model. Both match different
        // rows, so the id row must come first regardless of time.
        let mut rows = spans();
        rows.push(span("gemini-1", "other", "x", "2026-11-25T12:00:00Z"));

        let results = search(&rows, &query("gemini"));
        assert_eq!(results.hits.len(), 2);
        assert_eq!(results.hits[0].span.span_id, "gemini-1");
        assert_eq!(results.hits[0].matched, MatchField::SpanId);
        assert_eq!(results.hits[1].span.span_id, "def456");
        assert_eq!(results.hits[1].matched, MatchField::Model);
    }

    #[test]
    fn the_matched_field_is_reported_so_a_row_explains_itself() {
        assert_eq!(
            search(&spans(), &query("generatecontent")).hits[0].matched,
            MatchField::Name
        );
        assert_eq!(
            search(&spans(), &query("anthropic")).hits[0].matched,
            MatchField::Provider
        );
        assert_eq!(
            search(&spans(), &query("trace-abc")).hits[0].matched,
            MatchField::TraceId
        );
    }

    #[test]
    fn matching_is_case_insensitive() {
        assert_eq!(search(&spans(), &query("CLAUDE")).hits.len(), 2);
        assert_eq!(search(&spans(), &query("Messages")).hits.len(), 2);
    }

    #[test]
    fn a_query_with_no_match_returns_nothing_but_still_reports_the_scan() {
        let results = search(&spans(), &query("nothing-here"));
        assert!(results.is_empty());
        assert_eq!(results.scanned, 3);
        assert!(results.by_model.is_empty());
    }

    #[test]
    fn facets_count_hits_per_model_most_first() {
        let mut rows = spans();
        rows[1].model = "claude-opus-4".to_owned();

        let results = search(&rows, &query("claude"));
        assert_eq!(results.hits.len(), 3);
        assert_eq!(results.by_model, [("claude-opus-4".to_owned(), 3)]);
    }

    #[test]
    fn a_status_filter_narrows_before_ranking() {
        let mut rows = spans();
        rows[0].status = SpanStatus::Error;

        let results = search(
            &rows,
            &SearchQuery {
                text: String::new(),
                status: Some(SpanStatus::Error),
            },
        );

        assert_eq!(results.hits.len(), 1);
        assert_eq!(results.hits[0].span.span_id, "abc123");
        assert!(!SearchQuery::default().is_narrowed());
    }

    #[test]
    fn rows_with_the_same_field_keep_newest_first() {
        let results = search(&spans(), &query("claude-opus-4"));
        assert_eq!(
            results
                .hits
                .iter()
                .map(|hit| hit.span.span_id.as_str())
                .collect::<Vec<_>>(),
            ["abc123", "ghi789"]
        );
    }
}

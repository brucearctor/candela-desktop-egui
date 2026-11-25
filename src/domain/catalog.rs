//! The model catalog: what models exist, what they cost, and whether an admin
//! may change them.
//!
//! The catalog is served by the team backend, not the local proxy. In solo mode
//! the RPC answers Unimplemented, and the page says so instead of showing an
//! empty catalog as though there were no models.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogEntry {
    pub model_id: String,
    pub provider: String,
    pub display_name: String,
    pub input_per_million: f64,
    pub output_per_million: f64,
    pub enabled: bool,
    /// `chat`, `embedding`, `image`, or empty when the backend does not say.
    pub category: String,
    pub context_window: i64,
    pub aliases: Vec<String>,
}

impl CatalogEntry {
    /// What to show as the row title.
    pub fn title(&self) -> &str {
        if self.display_name.is_empty() {
            &self.model_id
        } else {
            &self.display_name
        }
    }

    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }

        self.model_id.to_lowercase().contains(&query)
            || self.title().to_lowercase().contains(&query)
            || self.provider.to_lowercase().contains(&query)
            || self
                .aliases
                .iter()
                .any(|alias| alias.to_lowercase().contains(&query))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub entries: Vec<CatalogEntry>,
    /// `config`, `firestore`, `postgres`, or empty when unknown.
    pub source: String,
    pub version: String,
    pub admin_editable: bool,
}

impl Catalog {
    pub fn enabled_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.enabled).count()
    }

    /// Distinct providers, sorted, for the filter menu.
    pub fn providers(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .entries
            .iter()
            .map(|entry| entry.provider.clone())
            .filter(|provider| !provider.is_empty())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Rows matching the search box and the provider filter, enabled first then
    /// alphabetical: a disabled model is usually the one being looked for by
    /// mistake, not the one being used.
    pub fn filtered(&self, query: &str, provider: Option<&str>) -> Vec<&CatalogEntry> {
        let mut rows: Vec<&CatalogEntry> = self
            .entries
            .iter()
            .filter(|entry| entry.matches(query))
            .filter(|entry| provider.is_none_or(|wanted| entry.provider == wanted))
            .collect();

        rows.sort_by(|a, b| {
            b.enabled
                .cmp(&a.enabled)
                .then_with(|| a.title().to_lowercase().cmp(&b.title().to_lowercase()))
        });
        rows
    }

    /// True when nothing is shown because the backend is read-only and reported
    /// no models at all.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn apply_enabled(&mut self, provider: &str, model_id: &str, enabled: bool) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.provider == provider && entry.model_id == model_id)
        {
            entry.enabled = enabled;
        }
    }

    pub fn remove(&mut self, provider: &str, model_id: &str) {
        self.entries
            .retain(|entry| !(entry.provider == provider && entry.model_id == model_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(model: &str, provider: &str, enabled: bool) -> CatalogEntry {
        CatalogEntry {
            model_id: model.to_owned(),
            provider: provider.to_owned(),
            display_name: String::new(),
            enabled,
            ..CatalogEntry::default()
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            entries: vec![
                entry("claude-opus-4", "anthropic", true),
                entry("claude-sonnet-4", "anthropic", false),
                entry("gemini-2.5-pro", "google", true),
            ],
            source: "config".to_owned(),
            admin_editable: false,
            version: "v1".to_owned(),
        }
    }

    #[test]
    fn a_display_name_wins_over_the_id() {
        let mut row = entry("gpt-5", "openai", true);
        assert_eq!(row.title(), "gpt-5");
        row.display_name = "GPT-5".to_owned();
        assert_eq!(row.title(), "GPT-5");
    }

    #[test]
    fn search_covers_id_provider_and_aliases() {
        let mut row = entry("claude-opus-4", "anthropic", true);
        row.aliases = vec!["opus".to_owned()];

        assert!(row.matches("claude"));
        assert!(row.matches("ANTHROPIC"));
        assert!(row.matches("opus"));
        assert!(!row.matches("gemini"));
        assert!(row.matches("   "));
    }

    #[test]
    fn filtering_puts_enabled_models_first_then_sorts_by_name() {
        let catalog = catalog();
        let rows = catalog.filtered("", None);

        assert_eq!(rows.len(), 3);
        assert!(rows[0].enabled && rows[1].enabled);
        assert_eq!(rows[0].model_id, "claude-opus-4");
        assert_eq!(rows[1].model_id, "gemini-2.5-pro");
        assert!(!rows[2].enabled);
    }

    #[test]
    fn the_provider_filter_narrows_to_one_provider() {
        let catalog = catalog();
        let rows = catalog.filtered("", Some("google"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider, "google");
    }

    #[test]
    fn providers_are_distinct_and_sorted() {
        assert_eq!(catalog().providers(), ["anthropic", "google"]);
    }

    #[test]
    fn toggling_and_removing_address_the_right_row() {
        let mut catalog = catalog();
        assert_eq!(catalog.enabled_count(), 2);

        catalog.apply_enabled("anthropic", "claude-sonnet-4", true);
        assert_eq!(catalog.enabled_count(), 3);

        catalog.remove("google", "gemini-2.5-pro");
        assert_eq!(catalog.entries.len(), 2);
        assert!(catalog.providers().iter().all(|p| p != "google"));
    }

    #[test]
    fn a_read_only_backend_with_no_models_is_empty_not_broken() {
        let empty = Catalog {
            source: "config".to_owned(),
            admin_editable: false,
            ..Catalog::default()
        };
        assert!(empty.is_empty());
        assert_eq!(empty.enabled_count(), 0);
    }
}

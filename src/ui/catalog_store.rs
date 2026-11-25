//! Catalog state: fetch, toggle, delete.
//!
//! Separate from the dashboard store because the two answer different backends
//! and fail independently: a proxy restart empties the traces, not the catalog.

use gpui_kit::*;

use crate::domain::catalog::Catalog;
use crate::services::catalog;
use crate::services::rpc::RpcError;

#[derive(Clone, Debug, Default)]
pub enum CatalogPhase {
    #[default]
    Empty,
    Loading,
    Ready(Catalog),
    /// The backend does not serve a catalog here (solo mode answers
    /// Unimplemented). Distinct from a failure: nothing is wrong.
    Unavailable,
    Failed(String),
}

pub struct CatalogStore {
    port: u16,
    phase: CatalogPhase,
    in_flight: bool,
}

impl CatalogStore {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            phase: CatalogPhase::Empty,
            in_flight: false,
        }
    }

    /// A store already holding a catalog, for tests and for screenshots.
    pub fn seeded(port: u16, catalog: Catalog) -> Self {
        Self {
            port,
            phase: CatalogPhase::Ready(catalog),
            in_flight: false,
        }
    }

    pub fn phase(&self) -> &CatalogPhase {
        &self.phase
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        match &self.phase {
            CatalogPhase::Ready(catalog) => Some(catalog),
            _ => None,
        }
    }

    pub fn is_fetching(&self) -> bool {
        self.in_flight
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.fetch(cx);
    }

    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        if self.in_flight {
            return;
        }
        self.in_flight = true;
        cx.notify();

        let port = self.port;
        let task = cx
            .background_executor()
            .spawn(async move { catalog::fetch(port, true) });

        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                this.in_flight = false;
                this.phase = match outcome {
                    Ok(catalog) => CatalogPhase::Ready(catalog),
                    Err(RpcError::Unimplemented) => CatalogPhase::Unavailable,
                    Err(error) => CatalogPhase::Failed(error.to_string()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Flips one entry. The row is updated only after the server accepts it, so
    /// a read-only backend cannot leave the table showing a state it refused.
    pub fn set_enabled(
        &mut self,
        provider: String,
        model_id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let port = self.port;
        let entry = self.catalog().and_then(|catalog| {
            catalog
                .entries
                .iter()
                .find(|entry| entry.provider == provider && entry.model_id == model_id)
                .cloned()
        });

        let Some(entry) = entry else { return };

        let task = cx
            .background_executor()
            .spawn(async move { catalog::set_enabled(port, &entry, enabled) });

        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                match outcome {
                    Ok(()) => {
                        if let CatalogPhase::Ready(catalog) = &mut this.phase {
                            catalog.apply_enabled(&provider, &model_id, enabled);
                        }
                    }
                    Err(error) => {
                        this.phase = CatalogPhase::Failed(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn delete(&mut self, provider: String, model_id: String, cx: &mut Context<Self>) {
        let port = self.port;
        let entry = self.catalog().and_then(|catalog| {
            catalog
                .entries
                .iter()
                .find(|entry| entry.provider == provider && entry.model_id == model_id)
                .cloned()
        });
        let Some(entry) = entry else { return };

        let task = cx
            .background_executor()
            .spawn(async move { catalog::delete(port, &entry) });

        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                match outcome {
                    Ok(()) => {
                        if let CatalogPhase::Ready(catalog) = &mut this.phase {
                            catalog.remove(&provider, &model_id);
                        }
                    }
                    Err(error) => {
                        this.phase = CatalogPhase::Failed(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use super::CatalogStore;
    use crate::domain::catalog::{Catalog, CatalogEntry};

    fn catalog() -> Catalog {
        Catalog {
            entries: vec![CatalogEntry {
                model_id: "claude-opus-4".to_owned(),
                provider: "anthropic".to_owned(),
                enabled: true,
                ..CatalogEntry::default()
            }],
            admin_editable: true,
            ..Catalog::default()
        }
    }

    #[test]
    fn a_seeded_store_exposes_its_catalog() {
        let store = CatalogStore::seeded(8181, catalog());
        assert!(store.catalog().is_some());
        assert!(!store.is_fetching());
    }

    #[test]
    fn an_unseeded_store_has_nothing_to_show() {
        let store = CatalogStore::seeded(8181, Catalog::default());
        assert!(store.catalog().unwrap().is_empty());
    }
}

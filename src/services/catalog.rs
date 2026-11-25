//! Reading the model catalog over Connect, and mapping it into domain values.

use crate::domain::catalog::{Catalog, CatalogEntry};
use crate::protos::candela::types::ModelCatalogEntry;
use crate::protos::candela::v1::ListModelCatalogResponse;
use crate::services::rpc::catalog::CatalogApi;
use crate::services::rpc::{ConnectClient, RpcError};

/// Maps one wire entry. Kept next to the fetch so a field added to the proto is
/// one place away from the UI that should show it.
fn to_domain(raw: &ModelCatalogEntry) -> CatalogEntry {
    CatalogEntry {
        model_id: raw.model_id.clone(),
        provider: raw.provider.clone(),
        display_name: raw.display_name.clone(),
        input_per_million: raw.input_per_million,
        output_per_million: raw.output_per_million,
        enabled: raw.enabled,
        category: raw.category.clone(),
        context_window: raw.context_window,
        aliases: raw.aliases.clone(),
    }
}

pub fn to_catalog(response: ListModelCatalogResponse) -> Catalog {
    Catalog {
        entries: response.models.iter().map(to_domain).collect(),
        source: response.source,
        version: response.version,
        admin_editable: response.admin_editable,
    }
}

/// Fetches the catalog from the proxy on `port`.
pub fn fetch(port: u16, include_disabled: bool) -> Result<Catalog, RpcError> {
    let api = CatalogApi::new(ConnectClient::new(port));
    api.list(include_disabled).map(to_catalog)
}

/// Flips one entry's `enabled` flag, touching no other field.
pub fn set_enabled(port: u16, entry: &CatalogEntry, enabled: bool) -> Result<(), RpcError> {
    let api = CatalogApi::new(ConnectClient::new(port));
    api.update(
        ModelCatalogEntry {
            model_id: entry.model_id.clone(),
            provider: entry.provider.clone(),
            enabled,
            ..Default::default()
        },
        &["enabled"],
    )
    .map(|_| ())
}

pub fn delete(port: u16, entry: &CatalogEntry) -> Result<(), RpcError> {
    let api = CatalogApi::new(ConnectClient::new(port));
    api.delete(&entry.provider, &entry.model_id).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use buffa::Message;

    /// Serves one encoded `ListModelCatalogResponse` over real HTTP.
    fn serve_catalog(response: ListModelCatalogResponse) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = response.encode_to_vec();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer);
                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/proto\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
            }
        });

        port.to_string()
    }

    #[test]
    fn a_real_encoded_response_becomes_domain_entries() {
        let response = ListModelCatalogResponse {
            models: vec![ModelCatalogEntry {
                model_id: "claude-opus-4".to_owned(),
                provider: "anthropic".to_owned(),
                display_name: "Claude Opus 4".to_owned(),
                input_per_million: 15.0,
                output_per_million: 75.0,
                enabled: true,
                category: "chat".to_owned(),
                context_window: 200_000,
                aliases: vec!["opus".to_owned()],
                ..Default::default()
            }],
            source: "config".to_owned(),
            version: "v1".to_owned(),
            admin_editable: true,
            ..Default::default()
        };

        let port = serve_catalog(response);
        let catalog = fetch(port.parse().unwrap(), true).unwrap();

        assert_eq!(catalog.source, "config");
        assert!(catalog.admin_editable);
        assert_eq!(catalog.entries.len(), 1);

        let entry = &catalog.entries[0];
        assert_eq!(entry.title(), "Claude Opus 4");
        assert_eq!(entry.input_per_million, 15.0);
        assert_eq!(entry.context_window, 200_000);
        assert_eq!(entry.aliases, ["opus"]);
        assert_eq!(catalog.enabled_count(), 1);
    }

    #[test]
    fn a_dead_proxy_is_a_transport_error_not_an_empty_catalog() {
        let error = fetch(1, true).unwrap_err();
        assert!(matches!(error, RpcError::Transport(_)));
    }
}

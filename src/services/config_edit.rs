//! Config edits that keep the file's comments and formatting.
//!
//! Users hand-edit this file, so a settings toggle must not flatten it into
//! regenerated YAML. `yaml-edit` mutates the parsed syntax tree in place, which
//! is the whole reason it is a dependency.

use std::path::Path;

use yaml_edit::{Document, Mapping};

use crate::domain::config::{CacheTtl, CachingMode};
use crate::services::config::ConfigError;

/// A config file that has been read, edited, and written back.
pub fn apply<F>(path: &Path, edit: F) -> Result<(), ConfigError>
where
    F: FnOnce(&Mapping),
{
    let text = std::fs::read_to_string(path).map_err(|error| ConfigError::Io {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;

    let document = text
        .parse::<Document>()
        .map_err(|error| ConfigError::Parse {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;

    let Some(root) = document.as_mapping() else {
        return Err(ConfigError::Parse {
            path: path.to_path_buf(),
            message: "the document root is not a mapping".to_owned(),
        });
    };

    edit(&root);
    write_atomic(path, &document.to_string())
}

/// Writes through a temporary file in the same directory, then renames.
///
/// A half-written config is worse than a failed save: the CLI reads this file on
/// startup, and a truncated one makes every provider look unconfigured.
fn write_atomic(path: &Path, contents: &str) -> Result<(), ConfigError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|error| ConfigError::Io {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;

    let temporary = path.with_extension("yaml.tmp");
    std::fs::write(&temporary, contents).map_err(|error| ConfigError::Io {
        path: temporary.clone(),
        message: error.to_string(),
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }

    std::fs::rename(&temporary, path).map_err(|error| ConfigError::Io {
        path: path.to_path_buf(),
        message: error.to_string(),
    })
}

/// Edits a child mapping, creating it when absent.
///
/// A newly created mapping must be filled *before* it is attached: attaching an
/// empty one and mutating it afterwards renders `key: {}`, because the parent has
/// already serialised the empty node.
fn edit_child(root: &Mapping, key: &str, edit: impl FnOnce(&Mapping)) {
    match root.get(key).and_then(|node| node.as_mapping().cloned()) {
        Some(existing) => edit(&existing),
        None => {
            let created = Mapping::new();
            edit(&created);
            root.set(key, created);
        }
    }
}

pub fn set_port(path: &Path, port: u16) -> Result<(), ConfigError> {
    apply(path, |root| root.set("port", port as i64))
}

pub fn set_lm_studio_port(path: &Path, port: u16) -> Result<(), ConfigError> {
    apply(path, |root| root.set("lmstudio_port", port as i64))
}

pub fn set_auto_start_proxy(path: &Path, enabled: bool) -> Result<(), ConfigError> {
    apply(path, |root| root.set("auto_start_proxy", enabled))
}

/// Writes the canonical nested keys the CLI reads today.
pub fn set_caching_mode(path: &Path, mode: CachingMode) -> Result<(), ConfigError> {
    apply(path, |root| {
        edit_child(root, "vertex_ai", |vertex| {
            edit_child(vertex, "anthropic", |anthropic| {
                anthropic.set("caching_mode", mode.as_str());
            });
        });
    })
}

pub fn set_cache_ttl(path: &Path, ttl: &CacheTtl) -> Result<(), ConfigError> {
    apply(path, |root| {
        edit_child(root, "vertex_ai", |vertex| {
            edit_child(vertex, "anthropic", |anthropic| {
                anthropic.set("cache_ttl", ttl.as_str());
            });
        });
    })
}

pub fn set_optimizations(
    path: &Path,
    semantic_cache: bool,
    context_compression: bool,
) -> Result<(), ConfigError> {
    apply(path, |root| {
        edit_child(root, "optimizations", |optimizations| {
            optimizations.set("semantic_cache", semantic_cache);
            optimizations.set("context_compression", context_compression);
        });
    })
}

/// Switches to team mode by writing `remote` and `audience`, or back to a solo
/// mode by removing both.
pub fn set_mode(
    path: &Path,
    remote: Option<&str>,
    audience: Option<&str>,
) -> Result<(), ConfigError> {
    apply(path, |root| match remote {
        Some(remote) => {
            root.set("remote", remote);
            if let Some(audience) = audience {
                root.set("audience", audience);
            }
        }
        None => {
            root.remove("remote");
            root.remove("audience");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITH_COMMENTS: &str = r#"# Candela configuration
# Do not commit secrets.
config_version: 1

port: 8181      # local proxy port
auto_start_proxy: true

providers:
  - name: anthropic
    models:
      - claude-opus-4

# Vertex settings below
vertex_ai:
  project: my-project
  region: europe-west4
"#;

    fn fixture(name: &str, contents: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("candela-config-edit-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    fn read(path: &std::path::Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn setting_the_port_keeps_comments_and_every_other_key() {
        let path = fixture("port.yaml", WITH_COMMENTS);
        set_port(&path, 9090).unwrap();
        let after = read(&path);

        assert!(after.contains("# Candela configuration"));
        assert!(after.contains("port: 9090"), "{after}");
        // The inline comment on the edited line survives.
        assert!(after.contains("# local proxy port"), "{after}");
        assert!(after.contains("claude-opus-4"));
        assert!(after.contains("project: my-project"));
    }

    #[test]
    fn caching_is_written_under_the_nested_keys_the_cli_reads() {
        let path = fixture("caching.yaml", WITH_COMMENTS);
        set_caching_mode(&path, CachingMode::SystemOnly).unwrap();
        set_cache_ttl(&path, &CacheTtl::OneHour).unwrap();
        let after = read(&path);

        assert!(after.contains("anthropic:"), "{after}");
        assert!(after.contains("caching_mode: system-only"), "{after}");
        assert!(after.contains("cache_ttl: 1h"), "{after}");
        // The deprecated flat keys are never written.
        assert!(!after.contains("prompt_caching"), "{after}");
    }

    #[test]
    fn an_absent_section_is_created_rather_than_refused() {
        let path = fixture("bare.yaml", "port: 8181\n");
        set_optimizations(&path, true, false).unwrap();
        let after = read(&path);

        assert!(after.contains("optimizations:"), "{after}");
        assert!(after.contains("semantic_cache: true"), "{after}");
        assert!(after.contains("context_compression: false"), "{after}");
    }

    #[test]
    fn switching_to_team_mode_adds_remote_and_back_removes_it() {
        let path = fixture("mode.yaml", WITH_COMMENTS);

        set_mode(&path, Some("https://team.example"), Some("aud-123")).unwrap();
        let team = read(&path);
        assert!(team.contains("remote: https://team.example"), "{team}");
        assert!(team.contains("audience: aud-123"), "{team}");

        set_mode(&path, None, None).unwrap();
        let solo = read(&path);
        assert!(!solo.contains("remote:"), "{solo}");
        assert!(!solo.contains("audience:"), "{solo}");
        assert!(solo.contains("providers:"), "unrelated keys stay: {solo}");
    }

    #[cfg(unix)]
    #[test]
    fn the_written_file_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let path = fixture("perms.yaml", "port: 8181\n");
        set_port(&path, 8182).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config is world readable: {mode:o}");
    }

    #[test]
    fn a_missing_file_reports_the_path_instead_of_creating_one() {
        let missing = std::env::temp_dir().join("candela-config-edit-tests/absent.yaml");
        let error = set_port(&missing, 1).unwrap_err();
        assert!(error.to_string().contains("absent.yaml"), "{error}");
    }
}

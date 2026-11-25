//! Merging the proxy endpoint into other tools' config files.
//!
//! Pure: these functions take a parsed config and return it changed, so the merge
//! rules are testable without touching a real Zed or Continue install. The rules
//! exist because these files are the user's: everything that is not ours must
//! survive untouched, and running the merge twice must not grow the file.

use serde_json::{Map, Value, json};

/// The title Continue shows for our entry. Also the key the merge replaces on.
pub const CONTINUE_TITLE: &str = "Candela (local proxy)";

/// The model name Zed shows. Also the key the merge replaces on.
pub const ZED_MODEL_NAME: &str = "candela";

/// Open Design requires a non-empty key, and the proxy does not check it.
pub const OPEN_DESIGN_KEY: &str = "candela";

/// Adds or replaces the Candela entry in Continue's `models` list.
///
/// Our entry goes first and the rest keep their order, because Continue shows the
/// list in file order and the proxy is what the user just configured.
pub fn merge_continue(config: &mut Value, endpoint: &str) {
    let root = as_object(config);

    let mut models: Vec<Value> = root
        .get("models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter(|model| model.get("title").and_then(Value::as_str) != Some(CONTINUE_TITLE))
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    models.insert(
        0,
        json!({
            "title": CONTINUE_TITLE,
            "provider": "openai",
            "model": "candela",
            "apiBase": endpoint,
        }),
    );

    root.insert("models".to_owned(), Value::Array(models));
}

/// Sets `language_models.openai.api_url` and upserts our model entry in Zed's
/// settings.
///
/// Zed's settings hold a great deal more than language models, so this reaches in
/// and back out again rather than rebuilding the document.
pub fn merge_zed(settings: &mut Value, endpoint: &str) {
    let root = as_object(settings);
    let language_models = child_object(root, "language_models");
    let openai = child_object(language_models, "openai");

    openai.insert("api_url".to_owned(), Value::String(endpoint.to_owned()));

    let mut models: Vec<Value> = openai
        .get("available_models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter(|model| model.get("name").and_then(Value::as_str) != Some(ZED_MODEL_NAME))
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    models.push(json!({ "name": ZED_MODEL_NAME, "max_tokens": 8192 }));
    openai.insert("available_models".to_owned(), Value::Array(models));
}

/// Sets the `openai` provider slot in an Open Design project's media config.
pub fn merge_open_design(config: &mut Value, endpoint: &str) {
    let root = as_object(config);
    let providers = child_object(root, "providers");

    providers.insert(
        "openai".to_owned(),
        json!({ "apiKey": OPEN_DESIGN_KEY, "baseUrl": endpoint }),
    );
}

/// The three copy-only snippets, for tools the app cannot write for.
pub fn continue_snippet(endpoint: &str) -> String {
    let mut value = json!({});
    merge_continue(&mut value, endpoint);
    pretty(&value)
}

pub fn zed_snippet(endpoint: &str) -> String {
    let mut value = json!({});
    merge_zed(&mut value, endpoint);
    pretty(&value)
}

pub fn open_design_snippet(endpoint: &str) -> String {
    let mut value = json!({});
    merge_open_design(&mut value, endpoint);
    pretty(&value)
}

/// Two-space indent and a trailing newline, matching what the Flutter writer
/// produced so a file it wrote does not churn when this one edits it.
pub fn pretty(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_owned());
    text.push('\n');
    text
}

/// Parses an existing config. An unreadable or non-object document becomes an
/// empty object: these files belong to other tools, and refusing to configure
/// because one was hand-broken helps nobody.
pub fn parse_or_empty(text: &str) -> Value {
    match serde_json::from_str::<Value>(text) {
        Ok(value @ Value::Object(_)) => value,
        _ => json!({}),
    }
}

fn as_object(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = json!({});
    }
    value.as_object_mut().expect("just made it an object")
}

fn child_object<'a>(parent: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let entry = parent.entry(key.to_owned()).or_insert_with(|| json!({}));
    as_object(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDPOINT: &str = "http://localhost:8181/v1";

    fn continue_config() -> Value {
        json!({
            "models": [
                { "title": "Claude", "provider": "anthropic", "model": "claude-opus-4" },
                { "title": CONTINUE_TITLE, "provider": "openai", "model": "candela", "apiBase": "http://old:1/v1" }
            ],
            "tabAutocompleteModel": { "title": "keep me" }
        })
    }

    #[test]
    fn continue_keeps_other_models_and_replaces_ours_first() {
        let mut config = continue_config();
        merge_continue(&mut config, ENDPOINT);

        let models = config["models"].as_array().unwrap();
        assert_eq!(models.len(), 2, "no duplicate Candela entry");
        assert_eq!(models[0]["title"], CONTINUE_TITLE);
        assert_eq!(models[0]["apiBase"], ENDPOINT);
        assert_eq!(models[1]["title"], "Claude", "the other model survives");
        assert_eq!(
            config["tabAutocompleteModel"]["title"], "keep me",
            "unrelated keys survive"
        );
    }

    #[test]
    fn continue_is_idempotent() {
        let mut once = continue_config();
        merge_continue(&mut once, ENDPOINT);

        let mut twice = once.clone();
        merge_continue(&mut twice, ENDPOINT);

        assert_eq!(once, twice, "re-running the merge must not grow the file");
    }

    #[test]
    fn continue_adds_a_models_list_to_a_bare_config() {
        let mut config = json!({});
        merge_continue(&mut config, ENDPOINT);

        assert_eq!(config["models"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn zed_sets_the_openai_url_and_keeps_everything_else() {
        let mut settings = json!({
            "theme": "One Dark",
            "language_models": {
                "ollama": { "api_url": "http://localhost:11434" },
                "openai": {
                    "version": "1",
                    "available_models": [
                        { "name": "gpt-5", "max_tokens": 4096 },
                        { "name": ZED_MODEL_NAME, "max_tokens": 1024 }
                    ]
                }
            }
        });

        merge_zed(&mut settings, ENDPOINT);

        assert_eq!(settings["theme"], "One Dark");
        assert_eq!(
            settings["language_models"]["ollama"]["api_url"],
            "http://localhost:11434"
        );

        let openai = &settings["language_models"]["openai"];
        assert_eq!(openai["api_url"], ENDPOINT);
        assert_eq!(openai["version"], "1", "other openai keys survive");

        let models = openai["available_models"].as_array().unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0]["name"], "gpt-5");
        assert_eq!(models[1]["name"], ZED_MODEL_NAME);
        assert_eq!(models[1]["max_tokens"], 8192, "our entry is updated");
    }

    #[test]
    fn zed_is_idempotent() {
        let mut settings = json!({ "theme": "One Dark" });
        merge_zed(&mut settings, ENDPOINT);
        let once = settings.clone();
        merge_zed(&mut settings, ENDPOINT);

        assert_eq!(settings, once);
    }

    #[test]
    fn zed_builds_the_nested_objects_when_absent() {
        let mut settings = json!({});
        merge_zed(&mut settings, ENDPOINT);

        assert_eq!(settings["language_models"]["openai"]["api_url"], ENDPOINT);
        assert_eq!(
            settings["language_models"]["openai"]["available_models"][0]["name"],
            ZED_MODEL_NAME
        );
    }

    #[test]
    fn open_design_upserts_the_openai_provider_only() {
        let mut config = json!({
            "providers": {
                "anthropic": { "apiKey": "sk-existing" },
                "openai": { "apiKey": "old", "baseUrl": "http://old:1/v1" }
            },
            "defaults": { "quality": "high" }
        });

        merge_open_design(&mut config, ENDPOINT);

        assert_eq!(config["providers"]["anthropic"]["apiKey"], "sk-existing");
        assert_eq!(config["providers"]["openai"]["baseUrl"], ENDPOINT);
        assert_eq!(config["providers"]["openai"]["apiKey"], OPEN_DESIGN_KEY);
        assert_eq!(config["defaults"]["quality"], "high");
    }

    #[test]
    fn a_corrupt_document_is_replaced_not_rejected() {
        let value = parse_or_empty("{not json");
        assert!(value.as_object().unwrap().is_empty());

        let mut array = parse_or_empty("[1, 2, 3]");
        assert!(array.as_object().unwrap().is_empty());

        merge_continue(&mut array, ENDPOINT);
        assert_eq!(array["models"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn the_snippets_are_valid_json_containing_the_endpoint() {
        for snippet in [
            continue_snippet(ENDPOINT),
            zed_snippet(ENDPOINT),
            open_design_snippet(ENDPOINT),
        ] {
            assert!(snippet.contains(ENDPOINT), "{snippet}");
            assert!(snippet.ends_with('\n'), "a file ends with a newline");
            let parsed: Value = serde_json::from_str(&snippet).expect("valid JSON");
            assert!(parsed.is_object());
        }
    }

    #[test]
    fn output_is_pretty_printed_with_a_trailing_newline() {
        let mut value = json!({});
        merge_zed(&mut value, ENDPOINT);
        let text = pretty(&value);

        assert!(text.contains("\n  \"language_models\""), "{text}");
        assert!(text.ends_with("}\n"), "{text}");
    }
}

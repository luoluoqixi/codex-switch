//! Patch the parsed source, keeping fields outside the form intact.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, TableLike, value};

pub(super) enum Draft {
    Codex(DocumentMut),
    Gateway(Value),
}

pub(super) enum ProviderAction<'a> {
    Add,
    Copy(&'a str),
    Rename(&'a str),
    Delete(&'a str),
}

fn table<'a>(mut node: &'a mut dyn TableLike, keys: &[&str]) -> Result<&'a mut dyn TableLike> {
    for key in keys {
        if !node.contains_key(key) {
            let child = if *key == "http_headers" {
                value(toml_edit::InlineTable::new())
            } else {
                Item::Table(Default::default())
            };
            node.insert(key, child);
        }
        node = node
            .get_mut(key)
            .and_then(Item::as_table_like_mut)
            .context(crate::tr!("visual.shape"))?;
    }
    Ok(node)
}

fn set_item(parent: &mut dyn TableLike, key: &str, mut new: Item) {
    if let Some(existing) = parent.get_mut(key) {
        if let (Some(old), Some(next)) = (existing.as_value(), new.as_value_mut()) {
            *next.decor_mut() = old.decor().clone();
        }
        *existing = new;
    } else {
        parent.insert(key, new);
    }
}

impl Draft {
    pub fn parse(text: &str, json: bool) -> Result<Self> {
        if json {
            let data: Value = serde_json::from_str(text).map_err(|e| {
                anyhow::anyhow!(crate::tr!("ag.syntax";line=e.line(),column=e.column()))
            })?;
            ensure!(data.is_object(), crate::tr!("ag.invalid"));
            Ok(Self::Gateway(data))
        } else {
            let doc = text.parse::<DocumentMut>().map_err(|error| {
                let offset = error.span().map_or(0, |r| r.start).min(text.len());
                let prefix = String::from_utf8_lossy(&text.as_bytes()[..offset]);
                anyhow::anyhow!(crate::tr!("store.invalid_toml_check_the_content_near_line_column";line=prefix.matches('\n').count()+1,column=prefix.rsplit('\n').next().unwrap_or_default().chars().count()+1))
            })?;
            Ok(Self::Codex(doc))
        }
    }
    pub fn render(&self, original: &str) -> Result<String> {
        match self {
            Self::Codex(doc) => Ok(doc.to_string()),
            Self::Gateway(data) => {
                let mut text = serde_json::to_string_pretty(data)?;
                if original.ends_with('\n') {
                    text.push('\n');
                }
                Ok(text)
            }
        }
    }
    fn item(&self, keys: &[&str]) -> Option<&Item> {
        let Self::Codex(doc) = self else { return None };
        keys.iter().try_fold(doc.as_item(), |v, key| v.get(*key))
    }
    pub fn keys(&self, keys: &[&str]) -> Vec<String> {
        match self {
            Self::Codex(_) => self
                .item(keys)
                .and_then(Item::as_table_like)
                .map(|t| t.iter().map(|(k, _)| k.to_owned()).collect())
                .unwrap_or_default(),
            Self::Gateway(data) => keys
                .iter()
                .fold(data, |v, key| &v[*key])
                .as_object()
                .map(|t| t.keys().cloned().collect())
                .unwrap_or_default(),
        }
    }
    pub fn get(&self, keys: &[&str]) -> String {
        match self {
            Self::Codex(_) => self
                .item(keys)
                .and_then(|v| {
                    v.as_str()
                        .map(String::from)
                        .or_else(|| v.as_bool().map(|b| b.to_string()))
                })
                .unwrap_or_default(),
            Self::Gateway(data) => {
                let v = keys.iter().fold(data, |v, key| &v[*key]);
                v.as_str()
                    .map(String::from)
                    .or_else(|| v.as_bool().map(|b| b.to_string()))
                    .unwrap_or_default()
            }
        }
    }
    pub fn put(&mut self, keys: &[&str], text: &str, boolean: bool) -> Result<()> {
        self.write(keys, (!text.is_empty()).then_some(text), boolean)
    }

    pub fn put_header(&mut self, keys: &[&str], text: &str) -> Result<()> {
        self.write(keys, Some(text), false)
    }

    fn write(&mut self, keys: &[&str], text: Option<&str>, boolean: bool) -> Result<()> {
        let (key, path) = keys.split_last().unwrap();
        match self {
            Self::Codex(doc) => {
                let t = table(doc.as_table_mut(), path)?;
                if let Some(text) = text {
                    set_item(
                        t,
                        key,
                        if boolean {
                            value(text == "true")
                        } else {
                            value(text)
                        },
                    );
                } else {
                    t.remove(key);
                }
            }
            Self::Gateway(data) => {
                let mut node = data;
                for part in path {
                    node = node
                        .as_object_mut()
                        .context(crate::tr!("visual.shape"))?
                        .entry(*part)
                        .or_insert_with(|| json!({}));
                }
                let object = node.as_object_mut().context(crate::tr!("visual.shape"))?;
                if let Some(text) = text {
                    object.insert(
                        key.to_string(),
                        if boolean {
                            json!(text == "true")
                        } else {
                            json!(text)
                        },
                    );
                } else {
                    object.remove(*key);
                }
            }
        }
        Ok(())
    }

    pub fn provider(&mut self, action: ProviderAction<'_>, id: &str) -> Result<()> {
        use ProviderAction::*;
        let Self::Codex(doc) = self else {
            unreachable!()
        };
        let providers = table(doc.as_table_mut(), &["model_providers"])?;
        if !matches!(action, Delete(_)) {
            ensure!(
                !id.trim().is_empty()
                    && id.trim() == id
                    && !id.chars().any(char::is_control)
                    && id != "openai"
                    && !providers.contains_key(id),
                crate::tr!("visual.id_error")
            );
        }
        let old = match action {
            Add => {
                let mut new = toml_edit::Table::new();
                new.insert("name", value(id));
                new.insert("wire_api", value("responses"));
                providers.insert(id, Item::Table(new));
                return Ok(());
            }
            Copy(old) => {
                let copy = providers
                    .get(old)
                    .context(crate::tr!("visual.shape"))?
                    .clone();
                providers.insert(id, copy);
                return Ok(());
            }
            Rename(old) | Delete(old) => old,
        };
        ensure!(old != "openai", crate::tr!("visual.id_error"));
        let rename = matches!(action, Rename(_));
        let mut references = vec![vec!["model_provider".to_string()]];
        for profile in self.keys(&["profiles"]) {
            references.push(vec!["profiles".into(), profile, "model_provider".into()]);
        }
        for path in references {
            let keys = path.iter().map(String::as_str).collect::<Vec<_>>();
            if self.get(&keys) == old {
                ensure!(rename, crate::tr!("visual.in_use"));
                self.put(&keys, id, false)?;
            }
        }
        let Self::Codex(doc) = self else {
            unreachable!()
        };
        let providers = table(doc.as_table_mut(), &["model_providers"])?;
        let entry = providers.remove(old).context(crate::tr!("visual.shape"))?;
        if rename {
            providers.insert(id, entry);
        }
        Ok(())
    }
    pub fn models(&self) -> Vec<String> {
        let Self::Gateway(data) = self else {
            return vec![];
        };
        data["models"]["list"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["modelId"].as_str().map(String::from))
            .collect()
    }
    pub fn set_models(&mut self, ids: &[String]) -> Result<()> {
        let Self::Gateway(data) = self else {
            unreachable!()
        };
        let models = data
            .as_object_mut()
            .unwrap()
            .entry("models")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .context(crate::tr!("visual.shape"))?;
        let list = models
            .entry("list")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .context(crate::tr!("visual.shape"))?;
        list.retain(|m| {
            m["modelId"]
                .as_str()
                .is_none_or(|s| ids.iter().any(|id| id == s))
        });
        for id in ids {
            if !list.iter().any(|m| m["modelId"] == *id) {
                list.push(json!({"modelId":id}));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_edits_preserve_comments_extensions_and_references() {
        let source = r#"# user note
model = 'old' # keep me
model_provider = "OpenAI"
[model_providers.OpenAI]
name = "Custom"
http_headers = { "X-Test" = "1" }
custom_setting = [1, 2]
[profiles.work]
model_provider = "OpenAI"
[features]
goals = false
extra = true
"#;
        let mut draft = Draft::parse(source, false).unwrap();
        assert_eq!(draft.render(source).unwrap(), source);
        draft.put(&["model"], "new", false).unwrap();
        draft.put(&["features", "goals"], "", true).unwrap();
        draft
            .put(&["features", "image_generation"], "false", true)
            .unwrap();
        draft
            .put_header(
                &["model_providers", "OpenAI", "http_headers", "X-Second"],
                "two",
            )
            .unwrap();
        assert!(
            draft
                .provider(ProviderAction::Delete("OpenAI"), "")
                .is_err()
        );
        assert!(draft.provider(ProviderAction::Add, "openai").is_err());
        assert!(draft.provider(ProviderAction::Add, "OpenAI").is_err());
        draft
            .provider(ProviderAction::Copy("OpenAI"), "backup")
            .unwrap();
        draft
            .provider(ProviderAction::Rename("OpenAI"), "Local")
            .unwrap();
        assert_eq!(draft.get(&["model_provider"]), "Local");
        assert_eq!(draft.get(&["profiles", "work", "model_provider"]), "Local");
        assert_eq!(
            draft.get(&["model_providers", "backup", "http_headers", "X-Second"]),
            "two"
        );
        draft
            .provider(ProviderAction::Delete("backup"), "")
            .unwrap();
        let source = draft.render(source).unwrap();
        for part in [
            "# user note",
            "# keep me",
            "custom_setting = [1, 2]",
            "extra = true",
            "image_generation = false",
        ] {
            assert!(source.contains(part), "{source}");
        }
        assert!(!source.contains("goals"));
        assert!(!source.contains("backup"));
        assert!(toml::from_str::<toml::Table>(&source).is_ok(), "{source}");
    }
    #[test]
    fn disabling_gateway_only_touches_enabled_and_model_edits_keep_metadata() {
        let source = r#"{"gateway":{"enabled":true,"apiKey":"demo","customHeaders":{"X":"a"}},"models":{"list":[{"modelId":"kept","displayName":"Test"},{"modelId":"removed"}]},"other":{"p":[1]}}"#;
        let mut draft = Draft::parse(source, true).unwrap();
        draft.put(&["gateway", "enabled"], "false", true).unwrap();
        let mut expected: Value = serde_json::from_str(source).unwrap();
        expected["gateway"]["enabled"] = json!(false);
        assert_eq!(
            serde_json::from_str::<Value>(&draft.render(source).unwrap()).unwrap(),
            expected
        );
        draft.set_models(&["kept".into(), "added".into()]).unwrap();
        let data: Value = serde_json::from_str(&draft.render(source).unwrap()).unwrap();
        assert_eq!(
            data["models"]["list"],
            json!([{"modelId":"kept","displayName":"Test"},{"modelId":"added"}])
        );
        assert!(data["gateway"].get("wireProtocol").is_none());
    }
    #[test]
    fn malformed_source_never_leaks_secrets() {
        for json in [true, false] {
            let error = Draft::parse("secret = 'do-not-print", json).err().unwrap();
            assert!(!error.to_string().contains("do-not-print"));
        }
    }
}

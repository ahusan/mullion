use mullion_hotkeys::Binding;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Global hotkeys, as action id to binding text. Only entries the user has
/// actually changed are stored; everything else comes from `ACTIONS`, so a
/// fresh `config.toml` stays short and a default can be changed later
/// without rewriting everyone's file.
///
/// Read leniently (see the `From` impl): one bad entry costs that entry, not
/// the whole config file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "toml::Table")]
pub struct HotkeyBindings {
    /// Flattened, so `[hotkeys]` in config.toml holds the action ids
    /// directly rather than nesting them under another key.
    #[serde(flatten)]
    pub overrides: BTreeMap<String, String>,
}

impl From<toml::Table> for HotkeyBindings {
    /// Unquoted `capture.screen = ".."` is the likeliest hand-edit, and TOML
    /// reads it as a nested table - so nested tables are joined back into
    /// dotted ids. A non-string value is logged and skipped.
    fn from(table: toml::Table) -> Self {
        fn flatten_into(out: &mut BTreeMap<String, String>, prefix: &str, table: toml::Table) {
            for (key, value) in table {
                let id = if prefix.is_empty() { key } else { format!("{prefix}.{key}") };
                match value {
                    toml::Value::String(text) => {
                        out.insert(id, text);
                    }
                    toml::Value::Table(nested) => flatten_into(out, &id, nested),
                    other => mullion_module_api::diagnostics::log(&format!(
                        "hotkeys: ignoring {id}: expected text like \"Ctrl+Alt+C\", got {other}"
                    )),
                }
            }
        }
        let mut overrides = BTreeMap::new();
        flatten_into(&mut overrides, "", table);
        Self { overrides }
    }
}

impl HotkeyBindings {
    /// Every rebindable action and its default chord. Three modifiers at
    /// once meaningfully cuts collision risk with other apps' global
    /// hotkeys - see `Modifiers::ctrl_alt_win`'s note.
    pub const ACTIONS: &'static [(&'static str, &'static str)] = &[
        ("window_snap.left", "Ctrl+Alt+Win+Left"),
        ("window_snap.right", "Ctrl+Alt+Win+Right"),
        ("window_snap.up", "Ctrl+Alt+Win+Up"),
        ("window_snap.down", "Ctrl+Alt+Win+Down"),
        ("capture.screen", "Ctrl+Alt+Win+C"),
        ("switcher.next", "Ctrl+Alt+Win+Tab"),
        ("clipboard.quick_paste", "Ctrl+Alt+Win+V"),
    ];

    /// The binding for `action`, or `None` if no such action exists.
    ///
    /// An override that does not parse is reported and ignored rather than
    /// leaving the action unbound: a typo in `config.toml` should cost the
    /// user their customisation, not the feature.
    pub fn get(&self, action: &str) -> Option<Binding> {
        let default = Self::ACTIONS
            .iter()
            .find(|(id, _)| *id == action)
            .map(|(_, default)| *default)?;

        if let Some(text) = self.overrides.get(action) {
            match text.parse::<Binding>() {
                Ok(binding) => return Some(binding),
                Err(e) => mullion_module_api::diagnostics::log(&format!(
                    "hotkeys: ignoring {action} override: {e}"
                )),
            }
        }
        default.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_reproduce_todays_chords_exactly() {
        // An existing install must see no behavioural change on upgrade.
        let bindings = HotkeyBindings::default();
        assert_eq!(
            bindings.get("window_snap.left").unwrap().to_string(),
            "Ctrl+Alt+Win+Left"
        );
        assert_eq!(
            bindings.get("capture.screen").unwrap().to_string(),
            "Ctrl+Alt+Win+C"
        );
        assert_eq!(
            bindings.get("switcher.next").unwrap().to_string(),
            "Ctrl+Alt+Win+Tab"
        );
    }

    #[test]
    fn every_declared_action_has_a_parseable_default() {
        for (action, default) in HotkeyBindings::ACTIONS {
            let parsed: Result<Binding, _> = default.parse();
            assert!(parsed.is_ok(), "{action}'s default {default:?} does not parse");
            assert_eq!(HotkeyBindings::default().get(action), parsed.ok());
        }
    }

    #[test]
    fn a_user_override_replaces_the_default() {
        let mut bindings = HotkeyBindings::default();
        bindings
            .overrides
            .insert("capture.screen".to_string(), "Ctrl+Shift+4".to_string());
        assert_eq!(
            bindings.get("capture.screen").unwrap().to_string(),
            "Ctrl+Shift+4"
        );
    }

    #[test]
    fn an_unparseable_override_falls_back_to_the_default() {
        // A typo in config.toml must unbind nothing - the module keeps
        // working on its default chord and the problem goes to the log.
        let mut bindings = HotkeyBindings::default();
        bindings
            .overrides
            .insert("capture.screen".to_string(), "Ctrl+Banana".to_string());
        assert_eq!(
            bindings.get("capture.screen").unwrap().to_string(),
            "Ctrl+Alt+Win+C"
        );
    }

    #[test]
    fn an_unknown_action_has_no_binding() {
        assert!(HotkeyBindings::default().get("nope.nope").is_none());
    }
}

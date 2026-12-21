//! Closed presets for the Claude settings injector.
//!
//! The injector deliberately accepts only the four reviewed settings below and only the
//! literal strings listed here. Labels live in the GUI; persistence stores the canonical
//! field ids and exact values written to `settings.json`. No arbitrary input is accepted.
//!
//! Ownership metadata is kept in the encrypted vault, never in Claude's settings file.
//! It records the original value (or absence) and the last value this tool wrote so a
//! later restore can be exact and an external edit can be detected instead of clobbered.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InjectorField {
    AutoCompactWindow,
    DisableArtifact,
    DefaultMode,
    DisableNonessentialTraffic,
}

impl InjectorField {
    pub const ALL: [Self; 4] = [
        Self::AutoCompactWindow,
        Self::DisableArtifact,
        Self::DefaultMode,
        Self::DisableNonessentialTraffic,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::AutoCompactWindow => "auto_compact_window",
            Self::DisableArtifact => "disable_artifact",
            Self::DefaultMode => "default_mode",
            Self::DisableNonessentialTraffic => "disable_nonessential_traffic",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.id() == id)
    }

    /// Environment targets are string members of the top-level `env` object.
    /// `DefaultMode` is the sole nested permissions target.
    pub fn env_key(self) -> Option<&'static str> {
        match self {
            Self::AutoCompactWindow => Some("CLAUDE_CODE_AUTO_COMPACT_WINDOW"),
            Self::DisableArtifact => Some("CLAUDE_CODE_DISABLE_ARTIFACT"),
            Self::DefaultMode => None,
            Self::DisableNonessentialTraffic => Some("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"),
        }
    }

    pub fn is_env(self) -> bool {
        self.env_key().is_some()
    }

    /// Exact strings this tool may write. `None` (do not inject) is never passed here.
    /// Note there is no `"0"`/`"false"` choice for the two disable flags: for those
    /// variables any non-empty value, including `"0"`, still disables the feature.
    pub fn allowed(self) -> &'static [&'static str] {
        match self {
            Self::AutoCompactWindow => &["200000", "400000", "600000", "800000", "1000000"],
            Self::DisableArtifact => &["1"],
            Self::DefaultMode => &[
                "default",
                "acceptEdits",
                "plan",
                "auto",
                "dontAsk",
                "bypassPermissions",
            ],
            Self::DisableNonessentialTraffic => &["1"],
        }
    }

    pub fn accepts(self, value: &str) -> bool {
        self.allowed().iter().any(|allowed| *allowed == value)
    }
}

/// A value currently present in settings.json, as seen by a fresh read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InjectorValue {
    Absent,
    Text(String),
    /// Present but not a JSON string (or its container has the wrong type). Never
    /// overwritten or used as an original value by the injector.
    Unsupported,
}

impl InjectorValue {
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }
}

/// Original value captured on first injection. A present non-string original is never
/// taken over, so only absence or an existing string needs to be remembered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectorOwnership {
    pub field: InjectorField,
    /// Last value written by this tool. Live settings are compared against it before
    /// any update or restore; disagreement means a third party changed the field.
    pub written: String,
    /// Value before this tool's first write; `None` means the member was absent.
    pub original: Option<String>,
}

/// Vault-side injector state. `created_*` records that the injector created a previously
/// absent container object, allowing restore to prune only a still-empty container it
/// owns rather than leaving `"env": {}` / `"permissions": {}` behind.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectorMeta {
    #[serde(default)]
    pub entries: Vec<InjectorOwnership>,
    #[serde(default)]
    pub created_env: bool,
    #[serde(default)]
    pub created_permissions: bool,
}

impl InjectorMeta {
    pub fn owned(&self, field: InjectorField) -> Option<&InjectorOwnership> {
        self.entries.iter().find(|entry| entry.field == field)
    }

    pub fn owned_mut(&mut self, field: InjectorField) -> Option<&mut InjectorOwnership> {
        self.entries.iter_mut().find(|entry| entry.field == field)
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut seen = Vec::new();
        for entry in &self.entries {
            if seen.contains(&entry.field) {
                return Err("本地数据损坏：注入记录包含重复配置项".to_string());
            }
            seen.push(entry.field);
            if !entry.field.accepts(&entry.written) {
                return Err("本地数据损坏：注入记录包含不支持的预设值".to_string());
            }
            if entry.original.as_deref() == Some(entry.written.as_str()) {
                // Allowed after changing an injected value back to an equal original;
                // it is harmless and makes restore a metadata-only operation.
            }
        }
        let any_env = self.entries.iter().any(|entry| entry.field.is_env());
        let any_default_mode = self.entries.iter().any(|entry| entry.field == InjectorField::DefaultMode);
        if (self.created_env && !any_env) || (self.created_permissions && !any_default_mode) {
            return Err("本地数据损坏：注入容器记录不一致".to_string());
        }
        Ok(())
    }
}

/// One field changed by a pending injector write. Debug never prints values.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectorChange {
    pub field: InjectorField,
    /// Present string before this write; `None` means absent.
    pub before: Option<String>,
    /// Present string after this write; `None` means removed.
    pub after: Option<String>,
}

impl std::fmt::Debug for InjectorChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InjectorChange")
            .field("field", &self.field.id())
            .field("before_present", &self.before.is_some())
            .field("after_present", &self.after.is_some())
            .finish()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InjectorRecord {
    pub created_at: String,
    pub changes: Vec<InjectorChange>,
}

impl InjectorRecord {
    pub fn validate(&self) -> Result<(), String> {
        if self.changes.is_empty() {
            return Err("本地数据损坏：注入记录没有字段变化".to_string());
        }
        let mut seen = Vec::new();
        for change in &self.changes {
            if seen.contains(&change.field) || change.before == change.after {
                return Err("本地数据损坏：注入记录无效或重复".to_string());
            }
            seen.push(change.field);
            for value in [change.before.as_deref(), change.after.as_deref()].into_iter().flatten() {
                if value.len() > 16 * 1024 * 1024 {
                    return Err("本地数据损坏：注入记录值过长".to_string());
                }
            }
        }
        Ok(())
    }
}

/// Desired staged value for every managed field: `None` means do not inject / restore.
pub type InjectorSelections = [(InjectorField, Option<String>); 4];

pub fn empty_selections() -> InjectorSelections {
    [
        (InjectorField::AutoCompactWindow, None),
        (InjectorField::DisableArtifact, None),
        (InjectorField::DefaultMode, None),
        (InjectorField::DisableNonessentialTraffic, None),
    ]
}

pub fn validate_selections(selections: &[(InjectorField, Option<String>)]) -> Result<(), String> {
    for field in InjectorField::ALL {
        let count = selections.iter().filter(|(f, _)| *f == field).count();
        if count != 1 {
            return Err("注入请求必须且只能包含每个配置项一次".to_string());
        }
    }
    if selections.len() != InjectorField::ALL.len() {
        return Err("注入请求包含未知配置项".to_string());
    }
    for (field, value) in selections {
        if let Some(value) = value {
            if !field.accepts(value) {
                return Err(format!("不支持的预设值：{}", field.id()));
            }
        }
    }
    Ok(())
}

/// Fresh live file values plus vault ownership metadata, returned by AppService.
#[derive(Clone, Debug)]
pub struct InjectorInspection {
    pub values: Vec<(InjectorField, InjectorValue)>,
    pub meta: InjectorMeta,
}

impl InjectorInspection {
    pub fn value(&self, field: InjectorField) -> &InjectorValue {
        self.values
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, value)| value)
            .unwrap_or(&InjectorValue::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_closed_and_map_to_exact_raw_strings() {
        assert!(InjectorField::AutoCompactWindow.accepts("400000"));
        assert!(!InjectorField::AutoCompactWindow.accepts("400k"));
        assert!(!InjectorField::AutoCompactWindow.accepts("4000000"));
        assert!(InjectorField::DisableArtifact.accepts("1"));
        assert!(!InjectorField::DisableArtifact.accepts("true"));
        assert!(!InjectorField::DisableArtifact.accepts("false"));
        assert!(InjectorField::DisableNonessentialTraffic.accepts("1"));
        assert!(!InjectorField::DisableNonessentialTraffic.accepts("0"));
        assert!(InjectorField::DefaultMode.accepts("bypassPermissions"));
        assert!(InjectorField::DefaultMode.accepts("default"));
        assert!(!InjectorField::DefaultMode.accepts("manual"));
        for field in InjectorField::ALL {
            assert_eq!(InjectorField::from_id(field.id()), Some(field));
            for value in field.allowed() {
                assert!(!value.is_empty() && !value.chars().any(char::is_whitespace));
            }
        }
    }

    #[test]
    fn selections_reject_freeform_missing_duplicate_and_unknown_fields() {
        let mut ok = empty_selections();
        ok[2].1 = Some("default".to_string());
        validate_selections(&ok).unwrap();
        ok[0].1 = Some("mostly".to_string());
        assert!(validate_selections(&ok).is_err());
        let mut missing = empty_selections();
        missing[1].1 = Some("1".to_string());
        let short = &missing[..3];
        assert!(validate_selections(short).is_err());
        let mut duplicate = missing.to_vec();
        duplicate[3] = (duplicate[2].0, duplicate[2].1.clone());
        assert!(validate_selections(&duplicate).is_err());
    }

    #[test]
    fn metadata_validation_flags_unknown_values_duplicates_and_dangling_containers() {
        let mut meta = InjectorMeta::default();
        meta.validate().unwrap();
        meta.entries.push(InjectorOwnership { field: InjectorField::DisableArtifact, written: "1".into(), original: None });
        meta.created_env = true;
        meta.validate().unwrap();
        meta.created_permissions = true;
        assert!(meta.validate().is_err());
        meta.created_permissions = false;
        meta.entries.push(InjectorOwnership { field: InjectorField::DisableArtifact, written: "1".into(), original: None });
        assert!(meta.validate().is_err());
        meta.entries.pop();
        meta.entries[0].written = "false".into();
        assert!(meta.validate().is_err());
    }
}
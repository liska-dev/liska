use serde::{Deserialize, Serialize};

/// One shell profile as reported by `profile.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProfileInfo {
    pub name: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// False when the program cannot be found; such a profile cannot be launched.
    pub available: bool,
    /// True for the profile that opens when none is named.
    pub is_default: bool,
}

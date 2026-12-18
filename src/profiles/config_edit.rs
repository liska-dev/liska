//! Writing profiles into `config.toml` without disturbing the rest of it.
//!
//! Like the other config edits in this codebase (`config reset-keys`, the
//! settings overlay) these are text edits, so comments, key order and unknown
//! keys survive. New `[[profiles]]` tables are appended at the end of the
//! file, which is valid wherever the existing ones are; the result is parsed
//! before it is written and the file is left alone if it would not parse.

use super::{detect, profiles_from_values, ShellProfile};

/// Top-level key recording that first-start detection has run, so deleting
/// every profile does not bring them back.
pub(crate) const DETECTED_MARKER_KEY: &str = "profiles_detected";

/// One profile as a `[[profiles]]` table.
pub(crate) fn render_profile(profile: &ShellProfile) -> String {
    let string = |value: &str| toml::Value::String(value.to_string()).to_string();
    let mut out = String::from("[[profiles]]\n");
    out.push_str(&format!("name = {}\n", string(&profile.name)));
    out.push_str(&format!("command = {}\n", string(&profile.command)));
    if !profile.args.is_empty() {
        let args = profile
            .args
            .iter()
            .map(|arg| string(arg))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("args = [{args}]\n"));
    }
    if let Some(cwd) = profile.cwd.as_deref() {
        out.push_str(&format!("cwd = {}\n", string(cwd)));
    }
    if !profile.env.is_empty() {
        let env = profile
            .env
            .iter()
            .map(|(key, value)| format!("{} = {}", string(key), string(value)))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("env = {{ {env} }}\n"));
    }
    out
}

/// `content` with the marker set and `profiles` appended.
pub(crate) fn add_profiles(content: &str, profiles: &[ShellProfile]) -> Result<String, String> {
    let original: toml::Value = content
        .parse()
        .map_err(|err| format!("config file is not valid TOML: {err}"))?;
    let mut updated = if original
        .get(DETECTED_MARKER_KEY)
        .and_then(toml::Value::as_bool)
        == Some(true)
    {
        content.to_string()
    } else {
        crate::config::upsert_top_level_bool(content, DETECTED_MARKER_KEY, true)
    };
    if !profiles.is_empty() {
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        for profile in profiles {
            updated.push('\n');
            updated.push_str(&render_profile(profile));
        }
    }
    let reparsed: toml::Value = updated.parse().map_err(|err| {
        format!("adding profiles would make the config file invalid TOML ({err}); add them by hand")
    })?;
    let expected = existing_profiles(&original).len() + profiles.len();
    if existing_profiles(&reparsed).len() != expected {
        return Err(
            "adding profiles would change the existing ones; add them to the config file by hand"
                .into(),
        );
    }
    Ok(updated)
}

/// The usable `[[profiles]]` entries of a parsed config file.
pub(crate) fn existing_profiles(config: &toml::Value) -> Vec<ShellProfile> {
    config
        .get("profiles")
        .and_then(toml::Value::as_array)
        .map(|values| profiles_from_values(values))
        .unwrap_or_default()
}

/// Whether first-start detection still has to run for this config text: it
/// has no profiles and no marker. An unreadable config is left alone.
pub(crate) fn needs_first_run_detection(content: &str) -> bool {
    let Ok(config) = content.parse::<toml::Value>() else {
        return false;
    };
    config.get(DETECTED_MARKER_KEY).is_none() && config.get("profiles").is_none()
}

/// First-start detection: when the config has no profiles and detection has
/// never run, detect and write the result. Errors are logged, never fatal.
pub(crate) fn ensure_first_run_detection() {
    if std::env::var_os("LISKA_SKIP_PROFILE_DETECTION").is_some() {
        return;
    }
    let path = crate::config::config_path();
    if let Err(err) = first_run_detection_at(&path, detect::detect_system) {
        tracing::warn!(err = %err, "shell profile detection was not saved");
    }
}

pub(crate) fn first_run_detection_at(
    path: &std::path::Path,
    detect: impl FnOnce() -> Vec<ShellProfile>,
) -> Result<bool, String> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("failed to read config: {err}")),
    };
    if !needs_first_run_detection(&content) {
        return Ok(false);
    }
    let detected = detect();
    crate::config::update_file_at(path, "shell profiles", |content| {
        if !needs_first_run_detection(content) {
            return Ok(content.to_string());
        }
        add_profiles(content, &detected)
    })?;
    Ok(true)
}

/// `liska profiles detect`: adds the detected profiles the config does not
/// have yet. Returns the profiles that were added.
pub(crate) fn redetect_at(
    path: &std::path::Path,
    detected: Vec<ShellProfile>,
    target_windows: bool,
    canonicalize: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<ShellProfile>, String> {
    let mut added = Vec::new();
    crate::config::update_file_at(path, "shell profiles", |content| {
        let config: toml::Value = content
            .parse()
            .map_err(|err| format!("config file is not valid TOML: {err}"))?;
        added = detect::missing_profiles(
            &existing_profiles(&config),
            detected,
            target_windows,
            canonicalize,
        );
        add_profiles(content, &added)
    })?;
    Ok(added)
}

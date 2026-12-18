pub(super) fn caller_pane_id() -> Option<String> {
    std::env::var("LISKA_PANE_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
}

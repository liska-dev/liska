#[path = "tab_bindings.rs"]
mod bindings;

pub(crate) use bindings::command;

pub(super) fn run_tab_command(args: &[String]) -> std::io::Result<i32> {
    super::run_json_request(bindings::request(args))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::api::schema::{TabCreateParams, TabListParams};

    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn simple_families_tab_rejects_invalid_grammar_before_transport() {
        for values in [
            vec![],
            vec!["unknown"],
            vec!["list", "--workspace"],
            vec!["create", "--cwd"],
            vec!["create", "--label"],
            vec!["create", "--env"],
            vec!["create", "--env", "NO_EQUALS"],
            vec!["create", "--focus=true"],
            vec!["get"],
            vec!["get", "2", "extra"],
            vec!["focus"],
            vec!["focus", "2", "extra"],
            vec!["rename", "2"],
            vec!["close"],
            vec!["close", "2", "extra"],
        ] {
            assert!(
                bindings::request(&args(&values)).is_err(),
                "argv: {values:?}"
            );
        }
    }

    #[test]
    fn tab_create_accepts_profile() {
        let request = bindings::request(&args(&["create", "--profile", "Git Bash", "--focus"]))
            .expect("tab create --profile");
        let crate::api::schema::Method::TabCreate(params) = request.method else {
            panic!("expected tab.create");
        };
        assert_eq!(params.profile.as_deref(), Some("Git Bash"));
        assert!(params.focus);

        let request = bindings::request(&args(&["create"])).unwrap();
        let crate::api::schema::Method::TabCreate(params) = request.method else {
            panic!("expected tab.create");
        };
        assert_eq!(params.profile, None);
        assert!(bindings::request(&args(&["create", "--profile"])).is_err());
    }

    #[test]
    fn tab_create_accepts_an_ssh_host_but_not_together_with_a_profile() {
        let request = bindings::request(&args(&["create", "--ssh", "web1"])).expect("--ssh");
        let crate::api::schema::Method::TabCreate(params) = request.method else {
            panic!("expected tab.create");
        };
        assert_eq!(params.ssh.as_deref(), Some("web1"));
        assert!(
            bindings::request(&args(&["create", "--ssh", "web1", "--profile", "bash"])).is_err()
        );
    }

    #[test]
    fn simple_families_tab_dto_literal_defaults() {
        let create: TabCreateParams = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(
            create,
            TabCreateParams {
                workspace_id: None,
                cwd: None,
                focus: false,
                label: None,
                env: HashMap::new(),
                profile: None,
                ssh: None,
            }
        );
        assert_eq!(
            serde_json::to_value(create).unwrap(),
            serde_json::json!({"focus": false})
        );
        assert_eq!(
            serde_json::to_value(TabListParams::default()).unwrap(),
            serde_json::json!({})
        );
    }
}

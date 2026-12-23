use crate::api::schema::{ProfileInfo, ResponseResult};
use crate::app::App;

use super::responses::encode_success;

impl App {
    /// `profile.list`: the configured shell profiles, for the profile picker.
    pub(super) fn handle_profile_list(&self, id: String) -> String {
        let default_name = self
            .state
            .default_shell_profile()
            .map(|profile| profile.name);
        let profiles = self
            .state
            .profiles_with_hosts()
            .iter()
            .map(|profile| ProfileInfo {
                name: profile.name.clone(),
                command: profile.command.clone(),
                args: profile.args.clone(),
                cwd: profile.cwd.clone(),
                available: profile.is_available(),
                is_default: Some(&profile.name) == default_name.as_ref(),
            })
            .collect();
        encode_success(id, ResponseResult::ProfileList { profiles })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use crate::api::schema::{
        EmptyParams, ErrorResponse, Method, PaneSplitParams, ProfileInfo, Request, ResponseResult,
        SplitDirection, SuccessResponse, TabCreateParams,
    };
    use crate::app::App;
    use crate::config::Config;
    use crate::profiles::ShellProfile;
    use crate::workspace::Workspace;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "liska-api-profiles-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    /// A profile whose program writes its marker variable and folder to
    /// `out`, then exits. Proves command, arguments, env and cwd all applied.
    fn probe_profile(name: &str, out: &Path, cwd: Option<&Path>) -> ShellProfile {
        ShellProfile {
            name: name.into(),
            command: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!(
                    "printf '%s|%s' \"$LISKA_PROFILE_PROBE\" \"$PWD\" > '{}'",
                    out.display()
                ),
            ],
            cwd: cwd.map(|cwd| cwd.display().to_string()),
            env: BTreeMap::from([("LISKA_PROFILE_PROBE".to_string(), name.to_string())]),
            ssh_host: None,
        }
    }

    fn wait_for_file(path: &Path) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(content) = std::fs::read_to_string(path) {
                if content.contains('|') {
                    return content;
                }
            }
            assert!(
                Instant::now() < deadline,
                "{} was never written",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn app_with_workspace(profiles: Vec<ShellProfile>) -> App {
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state.workspaces = vec![Workspace::test_new("profiles")];
        app.state.ensure_test_terminals();
        app.state.active = Some(0);
        app.state.selected = 0;
        // Panes without a profile exit at once instead of starting a real shell.
        app.state.default_shell = "/usr/bin/true".into();
        app.state.profiles = profiles;
        app
    }

    fn shutdown(app: &mut App) {
        let runtimes: Vec<_> = app.terminal_runtimes.drain().collect();
        for (_terminal_id, runtime) in runtimes {
            runtime.shutdown();
        }
    }

    fn split(app: &mut App, profile: Option<&str>) -> String {
        app.handle_api_request(Request {
            id: "req".into(),
            method: Method::PaneSplit(PaneSplitParams {
                workspace_id: None,
                target_pane_id: None,
                direction: SplitDirection::Right,
                ratio: None,
                cwd: None,
                focus: true,
                right_click: Default::default(),
                env: Default::default(),
                profile: profile.map(str::to_owned),
                ssh: None,
            }),
        })
    }

    fn focused_profile(app: &App) -> Option<ShellProfile> {
        let workspace = &app.state.workspaces[0];
        let pane = workspace.focused_pane_id().unwrap();
        let terminal_id = workspace.terminal_id(pane).unwrap();
        app.state.terminals[terminal_id].shell_profile.clone()
    }

    #[tokio::test]
    async fn pane_split_starts_the_named_profile_with_its_args_env_and_folder() {
        let dir = temp_dir("split");
        let out = dir.join("out");
        let start = dir.join("start here");
        std::fs::create_dir_all(&start).unwrap();
        let profile = probe_profile("probe", &out, Some(&start));
        let mut app = app_with_workspace(vec![profile.clone()]);

        let response = split(&mut app, Some("probe"));
        let success: SuccessResponse = serde_json::from_str(&response).unwrap();
        assert!(matches!(success.result, ResponseResult::PaneInfo { .. }));
        assert_eq!(wait_for_file(&out), format!("probe|{}", start.display()));
        // The pane remembers its profile.
        assert_eq!(focused_profile(&app), Some(profile));

        shutdown(&mut app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn tab_create_starts_the_named_profile() {
        let dir = temp_dir("tab");
        let out = dir.join("out");
        let profile = probe_profile("tab-probe", &out, None);
        let mut app = app_with_workspace(vec![profile.clone()]);

        let response = app.handle_api_request(Request {
            id: "req".into(),
            method: Method::TabCreate(TabCreateParams {
                workspace_id: None,
                cwd: Some(dir.display().to_string()),
                focus: true,
                label: None,
                env: Default::default(),
                profile: Some("TAB-PROBE".into()),
                ssh: None,
            }),
        });
        let success: SuccessResponse = serde_json::from_str(&response).unwrap();
        assert!(matches!(success.result, ResponseResult::TabCreated { .. }));
        // An explicit cwd wins over the profile; names match without case.
        assert_eq!(wait_for_file(&out), format!("tab-probe|{}", dir.display()));
        assert_eq!(focused_profile(&app), Some(profile));

        shutdown(&mut app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn unknown_or_missing_profiles_are_refused_without_creating_a_pane() {
        let mut app =
            app_with_workspace(vec![ShellProfile::new("gone", "/definitely/not/here/zsh")]);
        let panes_before = app.state.workspaces[0].tabs[0].layout.pane_ids().len();

        let error: ErrorResponse = serde_json::from_str(&split(&mut app, Some("nope"))).unwrap();
        assert_eq!(error.error.code, "profile_not_found");
        let error: ErrorResponse = serde_json::from_str(&split(&mut app, Some("gone"))).unwrap();
        assert_eq!(error.error.code, "profile_program_not_found");
        assert!(error.error.message.contains("/definitely/not/here/zsh"));

        let response = app.handle_api_request(Request {
            id: "req".into(),
            method: Method::TabCreate(TabCreateParams {
                workspace_id: None,
                cwd: None,
                focus: false,
                label: None,
                env: Default::default(),
                profile: Some("gone".into()),
                ssh: None,
            }),
        });
        let error: ErrorResponse = serde_json::from_str(&response).unwrap();
        assert_eq!(error.error.code, "profile_program_not_found");

        assert_eq!(
            app.state.workspaces[0].tabs[0].layout.pane_ids().len(),
            panes_before
        );
        assert_eq!(app.state.workspaces[0].tabs.len(), 1);
        shutdown(&mut app);
    }

    #[tokio::test]
    async fn plain_split_uses_default_profile_and_falls_back_to_default_shell() {
        let dir = temp_dir("default");
        let out = dir.join("out");
        let profile = probe_profile("chosen", &out, None);

        // No profiles at all: the old default_shell setting launches the pane.
        let mut app = app_with_workspace(Vec::new());
        let success: SuccessResponse = serde_json::from_str(&split(&mut app, None)).unwrap();
        assert!(matches!(success.result, ResponseResult::PaneInfo { .. }));
        assert_eq!(focused_profile(&app), None);
        shutdown(&mut app);

        // Profiles exist but default_shell is set and default_profile is not:
        // default_shell still decides.
        let mut app = app_with_workspace(vec![profile.clone()]);
        split(&mut app, None);
        assert_eq!(focused_profile(&app), None);
        shutdown(&mut app);

        // default_profile set: plain split uses it.
        let mut app = app_with_workspace(vec![profile.clone()]);
        app.state.default_profile = Some("chosen".into());
        split(&mut app, None);
        assert!(wait_for_file(&out).starts_with("chosen|"));
        assert_eq!(focused_profile(&app), Some(profile));
        shutdown(&mut app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn profile_list_reports_availability_and_the_default() {
        let mut app = app_with_workspace(vec![
            ShellProfile::new("sh", "/bin/sh").with_args(["-i"]),
            ShellProfile::new("gone", "/definitely/not/here/zsh"),
        ]);
        app.state.default_profile = Some("sh".into());
        let response = app.handle_api_request(Request {
            id: "req".into(),
            method: Method::ProfileList(EmptyParams::default()),
        });
        let success: SuccessResponse = serde_json::from_str(&response).unwrap();
        assert_eq!(
            success.result,
            ResponseResult::ProfileList {
                profiles: vec![
                    ProfileInfo {
                        name: "sh".into(),
                        command: "/bin/sh".into(),
                        args: vec!["-i".into()],
                        cwd: None,
                        available: true,
                        is_default: true,
                    },
                    ProfileInfo {
                        name: "gone".into(),
                        command: "/definitely/not/here/zsh".into(),
                        args: Vec::new(),
                        cwd: None,
                        available: false,
                        is_default: false,
                    },
                ],
            }
        );
        shutdown(&mut app);
    }

    #[tokio::test]
    async fn session_snapshot_keeps_each_panes_profile_and_restore_restarts_it() {
        let dir = temp_dir("restore");
        let out = dir.join("out");
        let profile = probe_profile("kept", &out, None);
        let mut app = app_with_workspace(vec![profile.clone()]);
        split(&mut app, Some("kept"));
        wait_for_file(&out);

        let snapshot = crate::persist::capture(
            &app.state.workspaces,
            &app.state.terminals,
            &app.terminal_runtimes,
            Some(0),
            0,
        );
        shutdown(&mut app);
        let saved: Vec<Option<&ShellProfile>> = snapshot.workspaces[0].tabs[0]
            .panes
            .values()
            .map(|pane| pane.shell_profile.as_ref())
            .collect();
        assert_eq!(saved.iter().filter(|saved| saved.is_some()).count(), 1);
        assert!(saved.contains(&Some(&profile)));
        assert!(saved.contains(&None));

        // Through JSON, as on disk; the profile is no longer in the config.
        let json = serde_json::to_string(&snapshot).unwrap();
        let snapshot: crate::persist::SessionSnapshot = serde_json::from_str(&json).unwrap();
        std::fs::remove_file(&out).unwrap();
        let (events, _rx) = tokio::sync::mpsc::channel(64);
        let (workspaces, terminals, runtimes) = crate::persist::restore_with_shell_config(
            &snapshot,
            None,
            24,
            80,
            0,
            crate::pane::PaneShellConfig::new(
                "/usr/bin/true",
                crate::config::ShellModeConfig::NonLogin,
            ),
            false,
            events,
            std::sync::Arc::new(tokio::sync::Notify::new()),
            std::sync::Arc::new(crate::render_signal::RenderSignal::new()),
        );
        assert!(wait_for_file(&out).starts_with("kept|"));
        let restored: Vec<Option<&ShellProfile>> = workspaces[0].tabs[0]
            .layout
            .pane_ids()
            .into_iter()
            .map(|pane| {
                let terminal_id = workspaces[0].tabs[0].terminal_id(pane).unwrap();
                terminals[terminal_id].shell_profile.as_ref()
            })
            .collect();
        assert_eq!(restored.iter().filter(|saved| saved.is_some()).count(), 1);
        assert!(restored.contains(&Some(&profile)));
        for (_id, runtime) in runtimes {
            runtime.shutdown();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn snapshots_written_before_profiles_existed_still_load() {
        let old = r#"{"cwd":"/tmp","label":"build","launch_argv":["just","dev"]}"#;
        let pane: crate::persist::PaneSnapshot = serde_json::from_str(old).unwrap();
        assert_eq!(pane.shell_profile, None);
        assert_eq!(pane.label.as_deref(), Some("build"));
        // A pane without a profile serializes exactly as before.
        assert_eq!(serde_json::to_string(&pane).unwrap(), old);

        let new = r#"{"cwd":"/tmp","shell_profile":{"name":"Ubuntu (WSL)","command":"wsl.exe","args":["-d","Ubuntu","--cd","~"]}}"#;
        let pane: crate::persist::PaneSnapshot = serde_json::from_str(new).unwrap();
        let profile = pane.shell_profile.as_ref().unwrap();
        assert_eq!(profile.name, "Ubuntu (WSL)");
        assert_eq!(profile.args, ["-d", "Ubuntu", "--cd", "~"]);
        assert_eq!(serde_json::to_string(&pane).unwrap(), new);
    }

    /// A stand-in for `ssh` that writes the arguments it got to `out`.
    fn stand_in_ssh(dir: &Path, out: &Path) -> String {
        use std::os::unix::fs::PermissionsExt;
        let program = dir.join("ssh");
        std::fs::write(
            &program,
            format!("#!/bin/sh\nprintf '%s|' \"$@\" > '{}'\n", out.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program.display().to_string()
    }

    fn split_to(app: &mut App, profile: Option<&str>, ssh: Option<&str>) -> String {
        app.handle_api_request(Request {
            id: "req".into(),
            method: Method::PaneSplit(PaneSplitParams {
                workspace_id: None,
                target_pane_id: None,
                direction: SplitDirection::Right,
                ratio: None,
                cwd: None,
                focus: true,
                right_click: Default::default(),
                env: Default::default(),
                profile: profile.map(str::to_owned),
                ssh: ssh.map(str::to_owned),
            }),
        })
    }

    #[tokio::test]
    async fn ssh_option_connects_with_the_users_ssh_and_names_the_pane_after_the_host() {
        let dir = temp_dir("ssh");
        let out = dir.join("out");
        let mut app = app_with_workspace(Vec::new());
        app.state.ssh.program = stand_in_ssh(&dir, &out);

        let response = split_to(&mut app, None, Some("deploy@web1"));
        let success: SuccessResponse = serde_json::from_str(&response).unwrap();
        assert!(matches!(success.result, ResponseResult::PaneInfo { .. }));
        assert_eq!(wait_for_file(&out), "deploy@web1|");
        let profile = focused_profile(&app).unwrap();
        assert_eq!(profile.ssh_host.as_deref(), Some("deploy@web1"));
        let workspace = &app.state.workspaces[0];
        let pane = workspace.focused_pane_id().unwrap();
        let terminal = &app.state.terminals[workspace.terminal_id(pane).unwrap()];
        app.state.pane_titles = true;
        assert_eq!(
            app.state.pane_frame_name(terminal).as_deref(),
            Some("deploy@web1")
        );

        shutdown(&mut app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn workspace_create_takes_an_ssh_host_for_its_first_pane() {
        let dir = temp_dir("ssh-workspace");
        let out = dir.join("out");
        let mut app = app_with_workspace(Vec::new());
        app.state.ssh.program = stand_in_ssh(&dir, &out);

        let response = app.handle_api_request(Request {
            id: "req".into(),
            method: Method::WorkspaceCreate(crate::api::schema::WorkspaceCreateParams {
                source_workspace_id: None,
                cwd: Some(dir.display().to_string()),
                focus: true,
                label: Some("production".into()),
                env: Default::default(),
                profile: None,
                ssh: Some("db".into()),
            }),
        });
        let _: SuccessResponse = serde_json::from_str(&response).unwrap();
        assert_eq!(wait_for_file(&out), "db|");
        let workspace = app.state.workspaces.last().unwrap();
        let pane = workspace.focused_pane_id().unwrap();
        let terminal = &app.state.terminals[workspace.terminal_id(pane).unwrap()];
        let profile = terminal.shell_profile.as_ref().unwrap();
        assert_eq!(profile.ssh_host.as_deref(), Some("db"));

        shutdown(&mut app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn hosts_that_ssh_would_read_as_options_are_refused() {
        let mut app = app_with_workspace(vec![ShellProfile::new("sh", "/bin/sh")]);
        app.state.ssh.program = "/bin/sh".into();
        let panes_before = app.state.workspaces[0].tabs[0].layout.pane_ids().len();

        for host in ["-oProxyCommand=touch /tmp/x", "web 1", ""] {
            let error: ErrorResponse =
                serde_json::from_str(&split_to(&mut app, None, Some(host))).unwrap();
            assert_eq!(error.error.code, "invalid_ssh_host", "{host:?}");
        }
        let error: ErrorResponse =
            serde_json::from_str(&split_to(&mut app, Some("sh"), Some("web1"))).unwrap();
        assert_eq!(error.error.code, "invalid_profile_request");
        app.state.ssh.program = "/definitely/not/here/ssh".into();
        let error: ErrorResponse =
            serde_json::from_str(&split_to(&mut app, None, Some("web1"))).unwrap();
        assert_eq!(error.error.code, "profile_program_not_found");

        assert_eq!(
            app.state.workspaces[0].tabs[0].layout.pane_ids().len(),
            panes_before
        );
        shutdown(&mut app);
    }
}

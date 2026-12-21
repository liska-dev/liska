use super::projection::{self, ParseError};
use crate::api::schema::server::ServerLiveHandoffProjection;
use crate::api::schema::{EmptyParams, Method, Request, ServerLiveHandoffParams};

pub(super) fn run_server_command(args: &[String]) -> std::io::Result<Option<i32>> {
    #[cfg(windows)]
    if args == ["--allow-unelevated-clients"] {
        crate::platform::allow_unelevated_clients();
        return Ok(None);
    }
    let Some(subcommand) = args.first().map(|arg| arg.as_str()) else {
        return Ok(None);
    };

    match subcommand {
        "stop" => server_stop(&args[1..]).map(Some),
        "live-handoff" => server_live_handoff(&args[1..]).map(Some),
        "--handoff-import" => Ok(None),
        "reload-config" => server_reload_config(&args[1..]).map(Some),
        "agent-manifests" => server_agent_manifests(&args[1..]).map(Some),
        "reload-agent-manifests" => server_reload_agent_manifests(&args[1..]).map(Some),
        "help" | "--help" | "-h" => {
            print_server_help();
            Ok(Some(0))
        }
        _ => {
            print_server_help();
            Ok(Some(2))
        }
    }
}

fn server_stop(args: &[String]) -> std::io::Result<i32> {
    let forget = match args {
        [] => false,
        [flag] if flag == "--forget" => true,
        _ => {
            eprintln!("usage: liska server stop [--forget]");
            return Ok(2);
        }
    };
    // A stopped Liska can still forget its windows.
    let running = !(forget && crate::session::active_server_is_absent());
    if running {
        if let Err(err) = crate::session::stop_active_server(forget) {
            eprintln!("{err}");
            return Ok(1);
        }
    }
    if forget {
        forget_saved_windows(running)?;
    }
    Ok(0)
}

/// The server forgets the saved windows as it stops: this command may run in one
/// of them and end with it. What is left to do here is for a server that was not
/// running, or one too old to know the option.
fn forget_saved_windows(was_running: bool) -> std::io::Result<()> {
    if !crate::session::active_server_saves_here() {
        return Ok(());
    }
    if was_running {
        // It may still be writing after its sockets are gone.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while crate::persist::has_saved_session() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    } else if !crate::persist::has_saved_session() {
        println!("There are no saved windows to forget.");
        return Ok(());
    }
    if crate::persist::has_saved_session() {
        crate::persist::SessionWriter::new(false).forget()?;
    }
    println!(
        "The next start begins without the old windows. A copy of their layout is in {}.",
        crate::persist::session_backups_dir().display()
    );
    Ok(())
}

fn server_reload_config(args: &[String]) -> std::io::Result<i32> {
    if !args.is_empty() {
        eprintln!("usage: liska server reload-config");
        return Ok(2);
    }

    super::print_response(&super::send_request(&Request {
        id: "cli:server:reload-config".into(),
        method: Method::ServerReloadConfig(EmptyParams::default()),
    })?)
}

fn server_agent_manifests(args: &[String]) -> std::io::Result<i32> {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => {
            eprintln!("usage: liska server agent-manifests [--json]");
            return Ok(2);
        }
    };

    let response = super::send_request(&Request {
        id: "cli:server:agent-manifests".into(),
        method: Method::ServerAgentManifests(EmptyParams::default()),
    })?;
    if json || response.get("error").is_some() {
        return super::print_response(&response);
    }

    print_agent_manifest_status(&response);
    Ok(0)
}

fn server_reload_agent_manifests(args: &[String]) -> std::io::Result<i32> {
    if !args.is_empty() {
        eprintln!("usage: liska server reload-agent-manifests");
        return Ok(2);
    }

    super::print_response(&super::send_request(&Request {
        id: "cli:server:reload-agent-manifests".into(),
        method: Method::ServerReloadAgentManifests(EmptyParams::default()),
    })?)
}

fn print_agent_manifest_status(response: &serde_json::Value) {
    let Some(manifests) = response["result"]["manifests"].as_array() else {
        return;
    };
    for manifest in manifests {
        let agent = manifest["agent"].as_str().unwrap_or("-");
        let source = manifest["source_kind"].as_str().unwrap_or("-");
        let active_version = manifest["active_version"].as_str().unwrap_or("-");
        let marker = if manifest["warning"].as_str().is_some() {
            "!"
        } else {
            " "
        };
        println!("{marker} {agent:<9} {source:<14} active {active_version}");
        if let Some(warning) = manifest["warning"].as_str() {
            println!("  {warning}");
        }
    }
}

pub(super) fn live_handoff_command() -> clap::Command {
    projection::command("live-handoff", ServerLiveHandoffProjection::arguments())
        .about("Hand off live panes to a new local server")
        .hide(true)
}

fn server_live_handoff(args: &[String]) -> std::io::Result<i32> {
    let params = match parse_live_handoff_params(args) {
        Ok(params) => params,
        Err(ParseError::Clap(error)) => return super::print_clap_error(&error),
        Err(ParseError::Usage(message)) => {
            eprintln!("{message}");
            return Ok(2);
        }
        Err(ParseError::Io(error)) => return Err(error),
    };

    // Live handoff is itself a protocol-mismatch recovery path, so it must
    // reach the running server without the normal CLI compatibility guard.
    let response = super::send_request_unchecked(&Request {
        id: "cli:server:live-handoff".into(),
        method: Method::ServerLiveHandoff(params),
    })?;
    if response.get("error").is_some() {
        let rendered = serde_json::to_string(&response).unwrap_or_else(|err| {
            format!(
                "{{\"error\":{{\"code\":\"render_failed\",\"message\":\"failed to render error response: {err}\"}}}}"
            )
        });
        eprintln!("{rendered}");
        return Ok(1);
    }

    eprintln!(
        "live handoff complete; server log: {}",
        crate::session::data_dir()
            .join("liska-server.log")
            .display()
    );
    Ok(0)
}

fn parse_live_handoff_params(args: &[String]) -> Result<ServerLiveHandoffParams, ParseError> {
    projection::parse(
        live_handoff_command().bin_name("liska server live-handoff"),
        args,
        ServerLiveHandoffProjection::from_matches,
    )
}

fn print_server_help() {
    eprintln!("liska server commands:");
    eprintln!("  liska server                run as headless server");
    #[cfg(windows)]
    eprintln!("  liska server --allow-unelevated-clients  allow ordinary same-account clients to control an elevated server");
    eprintln!("  liska server stop           stop the running server via the API socket");
    eprintln!("  liska server live-handoff   hand off live panes to a new local server");
    eprintln!("  liska server reload-config  reload config.toml in the running server");
    eprintln!("  liska server agent-manifests [--json]  show agent detection manifest status");
    eprintln!("  liska server reload-agent-manifests  reload agent detection manifests in the running server");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_handoff_projection_preserves_defaults_and_stays_hidden() {
        assert_eq!(
            serde_json::to_value(parse_live_handoff_params(&[]).unwrap()).unwrap(),
            serde_json::json!({})
        );
        assert!(live_handoff_command().is_hide_set());
        let args = vec!["--help".into()];
        assert!(
            matches!(parse_live_handoff_params(&args), Err(ParseError::Clap(error)) if error.exit_code() == 0)
        );
        for values in [
            vec!["--expected-protocol", "bad"],
            vec!["--expected-protocol", "4294967296"],
            vec!["--import-exe"],
            vec!["--other", "value"],
        ] {
            let args = values.into_iter().map(String::from).collect::<Vec<_>>();
            assert!(parse_live_handoff_params(&args).is_err());
        }
    }

    #[test]
    fn live_handoff_params_parse_remote_update_fields() {
        let args = vec![
            "--import-exe".to_string(),
            "/home/me/.local/bin/liska".to_string(),
            "--expected-protocol=9".to_string(),
            "--expected-version".to_string(),
            "0.6.2".to_string(),
        ];

        let params = parse_live_handoff_params(&args).expect("params");

        assert_eq!(
            params.import_exe.as_deref(),
            Some("/home/me/.local/bin/liska")
        );
        assert_eq!(params.expected_protocol, Some(9));
        assert_eq!(params.expected_version.as_deref(), Some("0.6.2"));
    }
}

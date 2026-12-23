//! `liska profiles list` and `liska profiles detect`.
//!
//! Both work on the config file directly and need no running server.

use super::{config_edit, detect, profile_statuses, real_canonicalize};

const USAGE: &str = "usage: liska profiles <list|detect>\n\n  list     Show the shell profiles in the config file, and the servers of ~/.ssh/config\n  detect   Look for shells again and add the ones that are missing";

pub(crate) fn run(args: &[String]) -> std::io::Result<i32> {
    crate::platform::begin_cli_output();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["list"] => Ok(list(false)),
        ["list", "--json"] => Ok(list(true)),
        ["detect"] => Ok(detect_command()),
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(0)
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(2)
        }
    }
}

fn list(json: bool) -> i32 {
    let config = crate::config::Config::load().config;
    let profiles = super::with_hosts(&config.profiles, &config.ssh);
    let (_, problems) = crate::ssh_hosts::host_profiles(&config.ssh);
    let statuses = profile_statuses(&profiles, config.default_profile.as_deref());
    if json {
        let items = statuses
            .iter()
            .map(|status| {
                serde_json::json!({
                    "name": status.profile.name,
                    "command": status.profile.command,
                    "args": status.profile.args,
                    "cwd": status.profile.cwd,
                    "env": status.profile.env,
                    "available": status.available,
                    "default": status.is_default,
                    "ssh_host": status.profile.ssh_host,
                })
            })
            .collect::<Vec<_>>();
        println!(
            "{}",
            serde_json::json!({ "profiles": items, "ssh_problems": problems })
        );
        return 0;
    }
    if statuses.is_empty() {
        println!(
            "No profiles in {}. Run `liska profiles detect` to add the shells on this machine.",
            crate::config::config_path().display()
        );
        return 0;
    }
    for status in &statuses {
        println!("{}", format_list_line(status));
    }
    for problem in &problems {
        eprintln!("ssh config: {problem}");
    }
    0
}

pub(crate) fn format_list_line(status: &super::ProfileStatus) -> String {
    let mut line = format!(
        "{} {}\t{}",
        if status.is_default { "*" } else { " " },
        status.profile.name,
        status.profile.command_line()
    );
    if !status.available {
        line.push_str("\t(not found)");
    }
    line
}

fn detect_command() -> i32 {
    let path = crate::config::config_path();
    match config_edit::redetect_at(
        &path,
        detect::detect_system(),
        cfg!(windows),
        &real_canonicalize,
    ) {
        Ok(added) if added.is_empty() => {
            println!(
                "No new profiles found. {} is unchanged apart from the detection marker.",
                path.display()
            );
            0
        }
        Ok(added) => {
            for profile in &added {
                println!("added: {}\t{}", profile.name, profile.command_line());
            }
            println!("Wrote {}.", path.display());
            println!(
                "If a Liska server is running, run `liska server reload-config` to use them now."
            );
            0
        }
        Err(err) => {
            eprintln!("error: {err}");
            1
        }
    }
}

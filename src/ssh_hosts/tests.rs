use std::path::{Path, PathBuf};

use super::*;

/// A home folder with a `.ssh` folder in it, for one test.
fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "liska-ssh-hosts-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".ssh")).unwrap();
    dir
}

fn write(path: &Path, content: &str) {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

fn hosts_of(content: &str) -> HostList {
    let home = home("content");
    let config = home.join(".ssh/config");
    write(&config, content);
    read_hosts(&config)
}

#[test]
fn hosts_come_in_the_order_of_the_config() {
    let list = hosts_of(
        "# servers\n\
         Host web1\n  User deploy\n  Port 2222\n\n\
         Host db\n  ProxyJump bastion\n\
         Host bastion\n",
    );
    assert_eq!(list.hosts, ["web1", "db", "bastion"]);
    assert!(list.problems.is_empty(), "{:?}", list.problems);
}

#[test]
fn keywords_ignore_case_and_may_use_an_equals_sign() {
    let list = hosts_of("HOST one\nhost=two\nHost = three\n\tHost\tfour\n");
    assert_eq!(list.hosts, ["one", "two", "three", "four"]);
}

#[test]
fn a_line_may_name_several_hosts_and_each_is_listed_once() {
    let list = hosts_of("Host web1 \"web2\"\nHost web2 db\n");
    assert_eq!(list.hosts, ["web1", "web2", "db"]);
}

#[test]
fn a_quoted_name_with_a_blank_is_not_a_host() {
    let list = hosts_of("Host \"with space\" web1\n");
    assert_eq!(list.hosts, ["web1"]);
    assert!(list.problems.is_empty(), "{:?}", list.problems);
}

#[test]
fn patterns_and_negations_are_not_servers() {
    let list = hosts_of(
        "Host *\n  ServerAliveInterval 30\nHost web-* !web-old db?\nHost *.example.com real\n",
    );
    assert_eq!(list.hosts, ["real"]);
}

#[test]
fn match_blocks_and_other_keywords_are_skipped() {
    let list =
        hosts_of("Match host web1 exec \"true\"\n  User other\nHostName 10.0.0.1\nHost web1\n");
    assert_eq!(list.hosts, ["web1"]);
}

#[test]
fn a_comment_after_the_names_ends_the_line() {
    let list = hosts_of("Host web1 # the front end\n");
    assert_eq!(list.hosts, ["web1"]);
}

#[test]
fn include_reads_files_relative_to_the_ssh_folder_and_from_home() {
    let home = home("include");
    let config = home.join(".ssh/config");
    write(
        &config,
        "Host first\nInclude work.conf ~/.ssh/extra/private.conf\nHost last\n",
    );
    write(&home.join(".ssh/work.conf"), "Host work1\nHost work2\n");
    write(&home.join(".ssh/extra/private.conf"), "Host nas\n");
    let list = read_hosts(&config);
    assert_eq!(list.hosts, ["first", "work1", "work2", "nas", "last"]);
    assert!(list.problems.is_empty(), "{:?}", list.problems);
}

#[test]
fn include_patterns_match_file_names_in_name_order() {
    let home = home("glob");
    let config = home.join(".ssh/config");
    write(&config, "Include config.d/*.conf\n");
    write(&home.join(".ssh/config.d/b.conf"), "Host b\n");
    write(&home.join(".ssh/config.d/a.conf"), "Host a\n");
    write(&home.join(".ssh/config.d/notes.txt"), "Host not-this\n");
    let list = read_hosts(&config);
    assert_eq!(list.hosts, ["a", "b"]);
}

#[test]
fn include_inside_include_is_followed() {
    let home = home("nested");
    let config = home.join(".ssh/config");
    write(&config, "Include one\n");
    write(&home.join(".ssh/one"), "Host one\nInclude two\n");
    write(&home.join(".ssh/two"), "Host two\n");
    assert_eq!(read_hosts(&config).hosts, ["one", "two"]);
}

#[test]
fn an_include_that_names_itself_stops_with_a_problem() {
    let home = home("loop");
    let config = home.join(".ssh/config");
    write(&config, "Host web1\nInclude config\n");
    let list = read_hosts(&config);
    assert_eq!(list.hosts, ["web1"]);
    assert_eq!(list.problems.len(), 1, "{:?}", list.problems);
    assert!(
        list.problems[0].contains("deeper than 16"),
        "{:?}",
        list.problems
    );
}

#[test]
fn a_missing_include_is_no_problem_as_for_ssh() {
    let list = hosts_of("Include nowhere.conf missing/*.conf\nHost web1\n");
    assert_eq!(list.hosts, ["web1"]);
    assert!(list.problems.is_empty(), "{:?}", list.problems);
}

#[test]
fn a_missing_config_has_no_hosts_and_no_problem() {
    let home = home("missing");
    assert_eq!(read_hosts(&home.join(".ssh/config")), HostList::default());
}

#[test]
fn lines_that_cannot_be_read_are_skipped_and_named() {
    let list = hosts_of("Host \"open\nHost\nHost web1\n");
    assert_eq!(list.hosts, ["web1"]);
    assert_eq!(list.problems.len(), 2, "{:?}", list.problems);
    assert!(list.problems[0].contains("line 1: a quote is not closed"));
    assert!(list.problems[1].contains("line 2: Host without a name"));
}

#[test]
fn patterns_in_folder_names_are_named_as_a_problem() {
    let list = hosts_of("Include */config\nHost web1\n");
    assert_eq!(list.hosts, ["web1"]);
    assert!(
        list.problems[0].contains("patterns in folder names are not read"),
        "{:?}",
        list.problems
    );
}

#[test]
fn glob_matches_stars_and_question_marks() {
    assert!(glob_matches("*.conf", "a.conf"));
    assert!(glob_matches("*", "anything"));
    assert!(glob_matches("web?.conf", "web1.conf"));
    assert!(glob_matches("a*b*c", "aXXbYYc"));
    assert!(!glob_matches("*.conf", "a.txt"));
    assert!(!glob_matches("web?.conf", "web10.conf"));
}

#[test]
fn the_ssh_section_lists_hosts_with_ssh_from_the_start() {
    let config = SshConfig::default();
    assert!(config.hosts);
    assert_eq!(config.program(), "ssh");
    let config = SshConfig {
        hosts: true,
        program: "  /opt/ssh/bin/ssh ".into(),
    };
    assert_eq!(config.program(), "/opt/ssh/bin/ssh");
}

#[test]
fn a_host_becomes_an_entry_that_runs_ssh_with_its_name() {
    let profile = host_profile("web1", &SshConfig::default());
    assert_eq!(profile.name, "web1 (ssh)");
    assert_eq!(profile.command, "ssh");
    assert_eq!(profile.args, ["web1"]);
    assert_eq!(profile.ssh_host.as_deref(), Some("web1"));
    assert_eq!(profile.command_line(), "ssh web1");
}

#[test]
fn no_entries_when_the_hosts_are_switched_off() {
    let config = SshConfig {
        hosts: false,
        program: String::new(),
    };
    assert_eq!(host_profiles(&config), (Vec::new(), Vec::new()));
}

#[test]
fn names_that_ssh_would_read_as_options_are_not_hosts() {
    let list = hosts_of("Host -oProxyCommand=evil web1\n");
    assert_eq!(list.hosts, ["web1"]);
    assert!(!is_safe_host("-p"));
    assert!(!is_safe_host("web 1"));
    assert!(!is_safe_host("web\u{7}"));
    assert!(is_safe_host("deploy@10.0.0.5"));
}

fn argv(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_destination_of_ssh_is_the_first_argument_that_is_no_option() {
    for (line, host) in [
        ("ssh web1", Some("web1")),
        ("/usr/bin/ssh deploy@web1 uptime", Some("deploy@web1")),
        ("ssh -p 2222 web1", Some("web1")),
        ("ssh -p2222 -vvv -t web1 tmux attach", Some("web1")),
        (
            "ssh -i ~/.ssh/work -J bastion -o ServerAliveInterval=30 db",
            Some("db"),
        ),
        ("ssh -4A -l deploy web2", Some("web2")),
        ("ssh -- web1", Some("web1")),
        ("C:\\Windows\\System32\\OpenSSH\\ssh.exe web1", Some("web1")),
        ("ssh -p", None),
        ("ssh", None),
        ("scp file web1:", None),
        ("bash -c ssh", None),
    ] {
        assert_eq!(ssh_destination(&argv(line)).as_deref(), host, "{line}");
    }
}

#[test]
fn an_ssh_in_a_job_is_found_among_its_processes() {
    let process = |pid, name: &str, line: &str| crate::platform::ForegroundProcess {
        pid,
        name: name.into(),
        argv0: None,
        argv: Some(argv(line)),
        cmdline: None,
    };
    let job = crate::platform::ForegroundJob {
        process_group_id: 7,
        processes: vec![process(7, "bash", "bash"), process(8, "ssh", "ssh -t web1")],
    };
    assert_eq!(ssh_destination_in_job(&job).as_deref(), Some("web1"));
    let job = crate::platform::ForegroundJob {
        process_group_id: 7,
        processes: vec![process(7, "vim", "vim notes.md")],
    };
    assert_eq!(ssh_destination_in_job(&job), None);
}

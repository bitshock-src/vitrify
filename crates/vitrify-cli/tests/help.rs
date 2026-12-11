//! The help: the root help for `vitrify` and `vitrify --help`, and each
//! command's long help, pinned by snapshots; every command says what it
//! reads, writes and prints and its exit statuses, and ends with the brief
//! that covers it.

use assert_cmd::Command;
use clap::{Command as Clap, CommandFactory};
use vitrify_cli::cli::Cli;
use vitrify_core::content::BRIEFS;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn tree() -> Clap {
    let mut cmd = Cli::command();
    cmd.build();
    cmd
}

/// Each command and the brief its help ends with.
const PROCEDURES: [(&str, &str); 15] = [
    ("init", "author"),
    ("probe", "author"),
    ("brief", "<task>"),
    ("schema", "author"),
    ("new", "author"),
    ("lint", "author"),
    ("plan", "change"),
    ("stamp", "change"),
    ("run", "run"),
    ("status", "run"),
    ("repair", "run"),
    ("edit", "run"),
    ("land", "run"),
    ("check", "generate"),
    ("note", "generate"),
];

fn long_help(name: &str) -> String {
    tree()
        .find_subcommand_mut(name)
        .unwrap_or_else(|| panic!("no command {name}"))
        .render_long_help()
        .to_string()
}

fn short_help(name: &str) -> String {
    tree()
        .find_subcommand_mut(name)
        .unwrap()
        .render_help()
        .to_string()
}

/// The binary, with a home `vitrify init` has set up.
fn vitrify(home: &tempfile::TempDir) -> Command {
    std::fs::write(
        home.path().join("config.toml"),
        vitrify_cli::config::DEFAULT_CONFIG,
    )
    .unwrap();
    let mut cmd = Command::cargo_bin("vitrify").unwrap();
    cmd.env("VITRIFY_HOME", home.path());
    cmd
}

#[test]
fn the_root_help_is_pinned() {
    let text = tree().render_help().to_string();
    insta::assert_snapshot!("root", text.replace(VERSION, "[version]"));
}

#[test]
fn vitrify_and_vitrify_help_print_the_root_help() {
    let want = tree().render_help().to_string();
    let home = tempfile::tempdir().unwrap();
    let out = vitrify(&home).arg("--help").assert().success();
    assert_eq!(String::from_utf8_lossy(&out.get_output().stdout), want);
    // `-h` prints the same text: the root has nothing more to say
    let out = vitrify(&home).arg("-h").assert().success();
    assert_eq!(String::from_utf8_lossy(&out.get_output().stdout), want);
    // no command: the help, as a usage error; no set-up is needed
    let empty = tempfile::tempdir().unwrap();
    let out = Command::cargo_bin("vitrify")
        .unwrap()
        .env("VITRIFY_HOME", empty.path())
        .assert()
        .code(1);
    assert_eq!(String::from_utf8_lossy(&out.get_output().stderr), want);
    assert!(out.get_output().stdout.is_empty());
}

#[test]
fn a_usage_error_exits_1_and_help_and_version_exit_0() {
    let home = tempfile::tempdir().unwrap();
    // 2 means findings or a Blocked run, so a usage error must not use it
    for args in [
        &["stamp"][..],
        &["schema", "foo"],
        &["run", "--bogus"],
        &["nope"],
    ] {
        let out = vitrify(&home).args(args).assert().code(1);
        let out = out.get_output();
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.starts_with("error: "), "{args:?}: {err}");
    }
    let out = vitrify(&home).arg("--version").assert().success();
    let version = String::from_utf8_lossy(&out.get_output().stdout).into_owned();
    assert!(version.starts_with("vitrify "), "{version}");
    vitrify(&home).args(["stamp", "--help"]).assert().success();
}

#[test]
fn the_root_help_names_both_entry_points_and_every_command_once() {
    let text = tree().render_help().to_string();
    assert!(text.starts_with(&format!(
        "vitrify {VERSION} — build decision-complete specs with concurrent coding agents\n"
    )));
    assert!(text.contains("the agent starts at `vitrify brief`"));
    assert!(text.contains("start with `vitrify new tdd <slug>`"));
    assert!(text.contains("never | head, | tail or | grep"));
    let listed: Vec<&str> = text
        .lines()
        .filter_map(|l| {
            ["Machine ", "Author ", "Build ", "Session ", "Agents "]
                .iter()
                .find_map(|h| l.strip_prefix(h))
        })
        .flat_map(|l| l.split('·'))
        .map(str::trim)
        .collect();
    let cmd = tree();
    let mut names: Vec<&str> = cmd
        .get_subcommands()
        .map(|c| c.get_name())
        .filter(|n| *n != "help")
        .collect();
    let mut shown = listed.clone();
    names.sort_unstable();
    shown.sort_unstable();
    assert_eq!(shown, names, "the commands the root help lists");
    assert_eq!(names.len(), PROCEDURES.len());
}

#[test]
fn every_command_help_is_pinned() {
    for (name, _) in PROCEDURES {
        insta::assert_snapshot!(name, long_help(name));
    }
}

#[test]
fn every_command_says_what_it_reads_writes_and_prints_and_how_it_exits() {
    for (name, _) in PROCEDURES {
        let help = long_help(name);
        for label in ["Reads:", "Writes:", "Prints:", "Exit status:", "Examples:"] {
            assert!(
                help.lines().any(|l| l.starts_with(label)),
                "vitrify {name}: no `{label}` block"
            );
        }
        let at = |label: &str| help.find(&format!("\n{label}")).unwrap();
        assert!(
            at("Reads:") < at("Writes:")
                && at("Writes:") < at("Prints:")
                && at("Prints:") < at("Exit status:"),
            "vitrify {name}: blocks out of order"
        );
        // every command's help names its exit statuses
        assert!(help.contains("Exit status: 0"), "vitrify {name}");
    }
}

#[test]
fn every_command_help_ends_with_the_brief_that_covers_it() {
    let tasks: Vec<&str> = BRIEFS.iter().map(|b| b.task).collect();
    for (name, task) in PROCEDURES {
        let line = format!("Procedure (read it whole): vitrify brief {task}");
        for help in [long_help(name), short_help(name)] {
            assert_eq!(
                help.trim_end().lines().last().unwrap(),
                line,
                "vitrify {name}"
            );
        }
        assert!(
            task == "<task>" || tasks.contains(&task),
            "{task} is a brief"
        );
    }
}

#[test]
fn every_command_is_covered_and_every_argument_has_help() {
    let cmd = tree();
    let mut names: Vec<&str> = cmd
        .get_subcommands()
        .map(|c| c.get_name())
        .filter(|n| *n != "help")
        .collect();
    let mut covered: Vec<&str> = PROCEDURES.iter().map(|(n, _)| *n).collect();
    names.sort_unstable();
    covered.sort_unstable();
    assert_eq!(names, covered);
    for sub in cmd.get_subcommands().filter(|c| c.get_name() != "help") {
        assert!(sub.get_about().is_some(), "{}: no about", sub.get_name());
        for arg in sub.get_arguments() {
            let id = arg.get_id().as_str();
            if id == "help" || id == "version" {
                continue;
            }
            assert!(
                arg.get_help().is_some(),
                "vitrify {} --{id}: no help",
                sub.get_name()
            );
        }
    }
}

#[test]
fn each_command_help_prints_through_the_binary() {
    let home = tempfile::tempdir().unwrap();
    for (name, task) in PROCEDURES {
        let out = vitrify(&home).args([name, "--help"]).assert().success();
        let text = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        assert_eq!(text, long_help(name), "vitrify {name} --help");
        assert!(text.trim_end().ends_with(&format!("vitrify brief {task}")));
    }
}

#[test]
fn help_needs_no_machine_set_up() {
    let empty = tempfile::tempdir().unwrap();
    for name in ["new", "run", "lint"] {
        Command::cargo_bin("vitrify")
            .unwrap()
            .env("VITRIFY_HOME", empty.path())
            .args([name, "--help"])
            .assert()
            .success();
    }
}

use std::time::Duration;

use assert_cmd::Command;
use predicates::prelude::*;

#[test]
fn help_lists_subcommands() {
    Command::cargo_bin("virtualether")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(
            predicate::str::contains("server")
                .and(predicate::str::contains("join"))
                .and(predicate::str::contains("status"))
                .and(predicate::str::contains("record")),
        );
}

#[test]
fn join_help_documents_options() {
    Command::cargo_bin("virtualether")
        .unwrap()
        .args(["join", "--help"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("--server")
                .and(predicate::str::contains("--name"))
                .and(predicate::str::contains("--channel"))
                .and(predicate::str::contains("--monitor")),
        );
}

#[test]
fn join_requires_server_and_name() {
    Command::cargo_bin("virtualether")
        .unwrap()
        .arg("join")
        .assert()
        .failure()
        .stderr(predicate::str::contains("--server").and(predicate::str::contains("--name")));
}

#[test]
fn server_with_missing_config_fails() {
    Command::cargo_bin("virtualether")
        .unwrap()
        .args(["server", "--config", "/ruta/que/no/existe.toml"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no se pudo leer"));
}

#[test]
fn status_unreachable_server_fails() {
    Command::cargo_bin("virtualether")
        .unwrap()
        .args(["status", "--server", "127.0.0.1:1", "--token", "x"])
        .timeout(Duration::from_secs(15))
        .assert()
        .failure()
        .stderr(predicate::str::contains("no respondió"));
}

#[test]
fn record_requires_output() {
    Command::cargo_bin("virtualether")
        .unwrap()
        .args(["record", "--server", "127.0.0.1:1", "--token", "x"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--out"));
}

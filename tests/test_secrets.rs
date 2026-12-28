use assert_cmd::Command;

mod common;

#[test]
fn test_secret_add_help() {
    common::isolate();
    Command::cargo_bin("heimdal")
        .unwrap()
        .args(["secret", "add", "--help"])
        .assert()
        .success();
}

#[test]
fn test_secret_list_help() {
    common::isolate();
    Command::cargo_bin("heimdal")
        .unwrap()
        .args(["secret", "list", "--help"])
        .assert()
        .success();
}

#[test]
fn test_secret_get_help() {
    common::isolate();
    Command::cargo_bin("heimdal")
        .unwrap()
        .args(["secret", "get", "--help"])
        .assert()
        .success();
}

#[test]
fn test_secret_remove_help() {
    common::isolate();
    Command::cargo_bin("heimdal")
        .unwrap()
        .args(["secret", "remove", "--help"])
        .assert()
        .success();
}

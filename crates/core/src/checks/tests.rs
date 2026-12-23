use super::*;
use crate::shellcmd::{Shell, parts};

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn kind_of(command: &str) -> Option<(CheckKind, Tool)> {
    recognise(&words(command), &[]).map(|r| (r.kind, r.tool))
}

#[test]
fn built_in_commands() {
    use CheckKind::{Build, Lint, Test};
    for command in [
        "cargo test",
        "cargo +nightly test -p core",
        "cargo nextest run --workspace",
        "npm test",
        "pnpm run test:unit",
        "yarn test",
        "vitest run",
        "npx jest",
        "pnpm exec vitest",
        "pytest -q",
        "python -m pytest",
        "go test ./...",
        "dotnet test",
    ] {
        assert_eq!(kind_of(command).map(|k| k.0), Some(Test), "{command}");
    }
    for command in [
        "cargo build",
        "cargo check",
        "npm run build:web",
        "tsc --noEmit",
        "go build",
        "dotnet build",
    ] {
        assert_eq!(kind_of(command).map(|k| k.0), Some(Build), "{command}");
    }
    for command in [
        "cargo clippy --all-targets",
        "cargo fmt --all --check",
        "eslint .",
        "ruff check",
        "go vet",
        "npm run lint",
    ] {
        assert_eq!(kind_of(command).map(|k| k.0), Some(Lint), "{command}");
    }
    for command in [
        "cargo fmt",
        "cargo run",
        "cargo test --help",
        "cargo test --no-run",
        "cargo test -- --list",
        "cargo nextest list",
        "pytest --collect-only",
        "python -m pytest --co -q",
        "go test -c ./pkg",
        "jest --showConfig",
        "npx jest --clearCache",
        "npm test -- --clearCache",
        "dotnet test --list-tests",
        "pytest --version",
        "vitest list",
        "ls",
        "echo cargo test",
    ] {
        assert_eq!(kind_of(command), None, "{command}");
    }
}

#[test]
fn workspace_entries_come_first_and_broken_ones_are_named() {
    let table: toml::Table = toml::from_str(
        "[[checks]]\nmatch = \"just ci\"\nkind = \"test\"\n\
         [[checks]]\nmatch = \"cargo build\"\nkind = \"lint\"\n\
         [[checks]]\nmatch = \"x\"\nkind = \"deploy\"\n\
         [[checks]]\nkind = \"test\"\n",
    )
    .unwrap();
    let (entries, skipped) = entries_from(table.get("checks"));
    assert_eq!(entries.len(), 2);
    assert_eq!(skipped.len(), 2);
    assert!(skipped[0].contains("(x)"), "{skipped:?}");
    let just = recognise(&words("just ci --fast"), &entries).unwrap();
    assert_eq!((just.kind, just.tool), (CheckKind::Test, Tool::Script));
    assert_eq!(
        recognise(&words("cargo build"), &entries).unwrap().kind,
        CheckKind::Lint
    );
    assert!(recognise(&words("just cider"), &entries).is_none());
    let (none, odd) = entries_from(Some(&toml::Value::Integer(1)));
    assert!(none.is_empty() && odd.len() == 1);
}

#[test]
fn scopes() {
    let of = |command: &str, below: &str| {
        scope("kiln", below, &recognise(&words(command), &[]).unwrap())
    };
    assert_eq!(of("cargo test", ""), "kiln/*");
    assert_eq!(of("cargo test", "crates/core"), "kiln/crates/core/*");
    assert_eq!(of("cargo test --workspace", "crates/core"), "kiln/*");
    assert_eq!(of("cargo test -p core -j 4", ""), "kiln: core");
    assert_eq!(of("cargo test parser", ""), "kiln: \"parser\"");
    assert_eq!(of("cargo test --lib", ""), "kiln: \"--lib\"");
    assert_eq!(of("pytest tests/unit", ""), "kiln/tests/unit");
    assert_eq!(of("pytest -k slow", ""), "kiln: \"slow\"");
    assert_eq!(of("go test ./pkg/...", ""), "kiln/pkg");
    assert_eq!(of("npm --prefix web test", ""), "kiln/web");
}

/// Every fixture is the output of a real run.
#[test]
fn counts_of_real_output() {
    let c = |passed, failed, skipped| {
        Some(Counts {
            passed,
            failed,
            skipped,
        })
    };
    macro_rules! case {
        ($file:literal, $tool:expr, $counts:expr, $failed:expr) => {{
            let out = plain(include_str!(concat!("fixtures/", $file, ".txt")));
            let expected: Option<Counts> = $counts;
            assert_eq!(counts($tool, &out), expected, $file);
            let failed = printed_test_failure($tool, &out) || printed_compile_failure($tool, &out);
            assert_eq!(failed, $failed, $file);
            let script = counts(Tool::Script, &out);
            assert_eq!(
                script.is_some(),
                expected.is_some(),
                "script reader: {}",
                $file
            );
        }};
    }
    use Tool::{CargoTest, Dotnet, Jest, Nextest, Pytest, Vitest};
    case!("cargo_test_pass", CargoTest, c(5, 0, 1), false);
    case!("cargo_test_fail", CargoTest, c(3, 1, 1), true);
    case!("cargo_test_zero", CargoTest, c(0, 0, 0), false);
    case!("cargo_compile", CargoTest, None, true);
    case!("rtk_cargo_test_pass", CargoTest, c(5, 0, 1), false);
    case!("rtk_cargo_test_fail", CargoTest, c(3, 1, 1), true);
    case!("rtk_compile", CargoTest, None, true);
    case!("nextest_pass", Nextest, c(4, 0, 1), false);
    case!("nextest_fail", Nextest, c(3, 1, 1), true);
    case!("rtk_nextest_pass", Nextest, c(4, 0, 1), false);
    case!("rtk_nextest_fail", Nextest, c(3, 1, 1), true);
    case!("vitest_pass", Vitest, c(2, 0, 1), false);
    case!("vitest_fail", Vitest, c(1, 1, 1), true);
    case!("rtk_vitest_pass", Vitest, c(2, 0, 1), false);
    case!("rtk_vitest_fail", Vitest, c(1, 1, 1), true);
    case!("jest_pass", Jest, c(2, 0, 1), false);
    case!("jest_fail", Jest, c(1, 1, 1), true);
    case!("rtk_jest_pass", Jest, c(2, 0, 1), false);
    case!("rtk_jest_fail", Jest, c(1, 1, 1), true);
    case!("pytest_pass", Pytest, c(2, 0, 1), false);
    case!("pytest_fail", Pytest, c(1, 1, 1), true);
    case!("pytest_q", Pytest, c(2, 0, 1), false);
    case!("pytest_zero", Pytest, c(0, 0, 0), false);
    case!("pytest_err", Pytest, c(0, 1, 0), true);
    case!("rtk_pytest_pass", Pytest, c(2, 0, 1), false);
    case!("rtk_pytest_fail", Pytest, c(1, 1, 1), true);
    case!("dotnet_pass", Dotnet, c(2, 0, 1), false);
    case!("dotnet_fail", Dotnet, c(1, 1, 1), true);
    case!("rtk_dotnet_fail", Dotnet, c(1, 1, 1), true);
    let rtk = include_str!("fixtures/rtk_dotnet_pass.txt");
    assert_eq!(counts(Dotnet, rtk), c(2, 0, 0));
}

fn exit(command: &str, at: usize, ok: bool) -> Exit {
    exit_of(&parts(command, Shell::Posix), at, ok, true)
}

#[test]
fn whose_exit_it_is() {
    assert_eq!(exit("cargo test", 0, true), Exit::Success);
    assert_eq!(
        exit("cd a && cargo test && echo ok", 1, true),
        Exit::Success
    );
    assert_eq!(exit("false; cargo test", 1, true), Exit::Success);
    for command in [
        "cargo test | tail",
        "cargo test || true",
        "cargo test; echo",
        "cargo test\necho",
        "cargo test &",
        "cargo test && echo || echo",
        "! cargo test",
        "cargo test && rg x f",
    ] {
        assert_eq!(exit(command, 0, true), Exit::NotOwn, "{command}");
    }
    assert_eq!(exit("true || cargo test", 1, true), Exit::NotOwn);
    assert_eq!(exit("cargo test", 0, false), Exit::Failure);
    assert_eq!(exit("cargo test | tail", 0, false), Exit::NotOwn);
}

#[test]
fn filters_that_could_hide_a_failure() {
    let shows = |command: &str| output_shows(&parts(command, Shell::Posix), 0, Tool::CargoTest);
    for command in [
        "cargo test 2>&1 | tail -20",
        "cargo test | grep \"test result\"",
        "cargo test 2>&1 | grep -E 'test result|FAILED|^error'",
        "cargo test || true",
    ] {
        assert!(shows(command), "{command}");
    }
    for command in [
        "cargo test | head -30",
        "cargo test 2>&1 | grep 'test result'",
        "cargo test |& grep 'test result'",
        "cargo test 2>errors.txt; echo",
        "cargo test | grep ok",
        "cargo test | grep 'test result: ok'",
        "cargo test | grep -v FAIL",
        "cargo test > log.txt",
        "cargo test &",
        "timeout 60 cargo test",
        "cargo test --no-fail-fast | tail -3",
    ] {
        assert!(!shows(command), "{command}");
    }
}

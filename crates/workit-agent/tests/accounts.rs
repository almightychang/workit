use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use tempfile::TempDir;
use workit_agent::{Account, AccountStore, Harness};

const CODEX: &str = r#"#!/bin/sh
while read -r asked; do
    case $asked in
        *'"id":"initialize"'*) echo '{"id":"initialize","result":{}}' ;;
        *'"id":"account/read"'*) echo "{\"id\":\"account/read\",\"result\":{\"account\":$ACCOUNT}}" ;;
        *'"id":"account/rateLimits/read"'*) echo "{\"id\":\"account/rateLimits/read\",$LIMITS}" ;;
    esac
done
"#;

fn account(dir: &TempDir, harness: Harness, program: &str) -> Account {
    let file = dir.path().join(harness.to_string());
    std::fs::write(&file, program).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = AccountStore { user_home: dir.path().into(), folder: dir.path().join("accounts"), programs: dir.path().into() };
    store.read().own(harness).clone()
}

fn codex(dir: &TempDir, signed_in: &str, limits: &str) -> Account {
    account(dir, Harness::Codex, &CODEX.replace("$ACCOUNT", &signed_in.replace('"', "\\\"")).replace("$LIMITS", &limits.replace('"', "\\\"")))
}

fn claude(dir: &TempDir, answer: &str) -> Account {
    account(dir, Harness::Claude, &format!("#!/bin/sh\nread -r asked\necho '{answer}'\nexec sleep 60\n"))
}

fn names(account: &Account) -> Option<Vec<String>> {
    account.limits().unwrap().map(|limits| limits.into_iter().map(|limit| limit.name).collect())
}

#[test]
fn codex_says_who_signed_in_and_how_much_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let limits = r#""result":{"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":7,"windowDurationMins":300}}}}"#;
    let account = codex(&dir, r#"{"type":"chatgpt","email":"a@b.c","workspaceName":"Team"}"#, limits);
    assert_eq!(account.identity().unwrap().as_deref(), Some("a@b.c, Team"));
    assert_eq!(names(&account), Some(vec!["5h".into()]));
}

#[test]
fn a_codex_account_without_a_plan_has_no_limits() {
    let dir = tempfile::tempdir().unwrap();
    for (signed_in, identity) in [("null", None), (r#"{"type":"apiKey"}"#, Some("apiKey"))] {
        let account = codex(&dir, signed_in, r#""error":{"message":"asked for nothing"}"#);
        assert_eq!(account.identity().unwrap().as_deref(), identity);
        assert_eq!(names(&account), None);
    }
}

#[test]
fn limits_codex_refuses_to_give_are_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let account = codex(&dir, r#"{"type":"chatgpt","email":null,"workspaceName":null}"#, r#""error":{"message":"try later"}"#);
    assert!(account.limits().unwrap_err().to_string().contains("try later"));
}

#[test]
fn claude_reports_its_limits_or_none_without_a_plan() {
    let dir = tempfile::tempdir().unwrap();
    let reports = r#"{"type":"assistant","usage_report":{"rate_limits":{"limits":[{"kind":"session","percent":3}]}}}"#;
    assert_eq!(names(&claude(&dir, reports)), Some(vec!["5h".into()]));
    assert_eq!(names(&claude(&dir, r#"{"type":"result"}"#)), None);
}

#[test]
fn an_account_whose_program_is_not_installed_has_no_limits() {
    let dir = tempfile::tempdir().unwrap();
    let store = AccountStore { user_home: dir.path().into(), folder: PathBuf::new(), programs: dir.path().into() };
    for harness in Harness::ALL {
        assert_eq!(names(store.read().own(harness)), None);
        assert!(store.read().own(harness).identity().is_err());
    }
}

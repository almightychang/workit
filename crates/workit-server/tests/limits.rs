use std::time::{Duration, Instant};

use workit_protocol::{AccountLimits, Limit};

#[allow(dead_code)]
mod fixture;

#[test]
fn the_overview_has_the_limits_of_each_account_that_has_some() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = fixture::start(&dir);
    let deadline = Instant::now() + Duration::from_secs(10);
    let limits = loop {
        let limits = workit.overview().unwrap().limits;
        if !limits.is_empty() || Instant::now() > deadline {
            break limits;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let session = Limit { name: "5h".into(), used: 12, resets_in: None };
    assert_eq!(limits, [AccountLimits { account: "claude".parse().unwrap(), limits: Some(vec![session]) }]);
}

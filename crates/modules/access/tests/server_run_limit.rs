//! The live policy beside a server run limit below a level's (#661). One test in a process of
//! its own: it installs the process-wide live-file writer and sets the checkout.
use serde_json::{json, Value};
use std::path::Path;
use webagent_access::policy_file::{
    check_server_limit, lowered_values, policy_digest, LIVE_POLICY,
};

const LOOP_RUNTIME: &str = "config/engine/loop-runtime.json";

fn shipped(file: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(file);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn save(checkout: &Path, file: &str, value: &Value) {
    let path = checkout.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[test]
fn a_server_limit_below_a_level_limit_lowers_the_level_instead_of_failing() {
    let checkout = tempfile::tempdir().unwrap();
    std::env::set_var("V3_CHECKOUT_ROOT", checkout.path());
    // As in the containers, the working directory is not the checkout.
    let elsewhere = tempfile::tempdir().unwrap();
    std::env::set_current_dir(elsewhere.path()).unwrap();
    webagent_configuration::live::install_writer(|_, _, _| Ok(()));
    let mut policy = shipped(LIVE_POLICY);
    policy["tiers"]["plus"]["max_active_runs"] = json!(9);
    save(checkout.path(), LIVE_POLICY, &policy);
    let mut runtime = shipped(LOOP_RUNTIME);
    let mut limit = |runs: u64| {
        runtime["scheduler"]["max_active_runs"] = json!(runs);
        save(checkout.path(), LOOP_RUNTIME, &runtime);
    };
    let root = checkout.path();

    // The first read of this process, as at a start: no last good version to fall back on.
    limit(4);
    let lowered = policy_digest(root).expect("the policy is in use with safe values");
    let (ceiling, above) = lowered_values(root).unwrap();
    assert_eq!(ceiling, 4);
    assert!(above
        .iter()
        .any(|found| found.tier == "plus" && found.name == "max_active_runs" && found.value == 9));
    assert!(above.iter().all(|found| found.tier != "administrator"));
    let mut expected = policy.clone();
    webagent_access::run_limits::lower_to_ceiling(&mut expected, 4);
    assert_eq!(lowered, webagent_configuration::digest(&expected));

    // The settings pages compare with the file's own values and still refuse such a limit.
    let refused = check_server_limit(4).unwrap_err().to_string();
    assert!(
        refused.contains("above the server's limit of 4"),
        "{refused}"
    );
    check_server_limit(64).unwrap();

    // Corrected: the levels' own values count again, without a restart.
    limit(64);
    assert_eq!(lowered_values(root).unwrap(), (64, vec![]));
    assert_eq!(
        policy_digest(root).unwrap(),
        webagent_configuration::digest(&policy)
    );

    // A policy that is invalid for another reason is still refused.
    policy["tiers"]["plus"]["max_active_runs"] = json!("many");
    save(checkout.path(), LIVE_POLICY, &policy);
    assert_eq!(
        policy_digest(root).unwrap(),
        webagent_configuration::digest(&shipped_with(9)),
        "the last good policy stays in use"
    );
}

fn shipped_with(runs: u64) -> Value {
    let mut policy = shipped(LIVE_POLICY);
    policy["tiers"]["plus"]["max_active_runs"] = json!(runs);
    policy
}

//! Background passes for one caller: renew or revoke admitted broker jobs, and record
//! content-free repository-change notices. Neither executes model instructions or
//! creates assistant replies. The root runs them for every user on a timer.
use crate::{trusted, AdministrationHost};
use anyhow::Result;
use serde_json::{json, Value};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use webagent_access::Permission;
use webagent_host_core::now;

/// Where the lease state of one session's renewal record is kept (`renewal::sent`).
fn renewed_key(sid: &str) -> String {
    format!("administrator_renewed:{sid}")
}

/// Renew each admitted job whose authority fingerprint is unchanged; revoke the rest and
/// drop their renewal records once the broker has confirmed. A lookup that is only unavailable skips the job this pass.
/// Authority is checked on every pass; the lease call itself goes out only when
/// `webagent_administration::renewal::due` says so (config/administration/job-renewal.json).
pub fn renew_jobs(
    host: &dyn AdministrationHost,
) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
    webagent_boundary::future(renew_jobs_body(host, now()))
}

/// `renew_jobs` at a given time (seconds); tests step it past a lease.
#[cfg(test)]
pub(crate) async fn renew_jobs_at(host: &dyn AdministrationHost, at: u64) -> Result<()> {
    renew_jobs_body(host, at).await
}

async fn renew_jobs_body(host: &dyn AdministrationHost, at: u64) -> Result<()> {
    use webagent_administration::renewal;
    let started = std::time::Instant::now();
    let store = host.store();
    let empty = json!({});
    let config = renewal::Config::live();
    let mut records = store.list("administrator_host:").await?;
    // Lease state of a record that is gone (revoked, or its session stopped) is dropped.
    let live: std::collections::HashSet<String> = records
        .iter()
        .filter_map(|r| r["session_id"].as_str().map(str::to_owned))
        .collect();
    for state in store.list("administrator_renewed:").await? {
        if let Some(sid) = state["record"]["session_id"]
            .as_str()
            .filter(|sid| !live.contains(*sid))
        {
            store.delete(&renewed_key(sid)).await?;
        }
    }
    // Over the cap, drop the records idle longest (never one whose last lease renewed a job, nor a
    // new one); every record left is renewed, so a running build is never starved by the cap.
    if records.len() > renewal::CAP {
        let mut states = Vec::with_capacity(records.len());
        for record in &records {
            if let Some(sid) = record["session_id"].as_str() {
                // A withdrawn record counts as never leased: its revoke is still owed.
                let state = if renewal::withdrawn(record) {
                    None
                } else {
                    store.get(&renewed_key(sid)).await?
                };
                states.push((sid.to_owned(), state));
            }
        }
        let drop = renewal::over_cap(&states, renewal::CAP);
        let mut dropped = std::collections::HashSet::new();
        for sid in &drop {
            let key = format!("administrator_host:{sid}");
            let listed = records.iter().find(|r| r["session_id"] == sid.as_str());
            // Re-read first: a build call that rewrote the record meanwhile keeps it.
            if store.get(&key).await?.as_ref() == listed {
                store.delete(&key).await?;
                store.delete(&renewed_key(sid)).await?;
                dropped.insert(sid.clone());
                tracing::warn!(sid, "renewal record dropped at the cap: idle longest");
            }
        }
        records.retain(|r| {
            r["session_id"]
                .as_str()
                .is_none_or(|sid| !dropped.contains(sid))
        });
    }
    for record in records {
        let (Some(sid), Some(run_id), Some(name)) = (
            record["session_id"].as_str(),
            record["run_id"].as_str(),
            record["tool_name"].as_str(),
        ) else {
            continue;
        };
        // Withdrawn stays withdrawn: a permission that came back never leases these jobs again.
        if renewal::withdrawn(&record) {
            if renewal::revoke_due(&record, at) {
                revoke(host, sid, record.clone(), at).await?;
            }
            continue;
        }
        let fresh = host.fingerprint(sid, run_id, name).await;
        if let Err(error) = &fresh {
            if error.downcast_ref::<crate::Unavailable>().is_some() {
                tracing::warn!(sid, error = %error, "renewal skipped: lookup unavailable");
                continue;
            }
        }
        // A refused lookup means build access itself ended; a different digest means a
        // building input (permission, deploy gate, Codebase Admin state) changed.
        let reason = if fresh.is_err() {
            "revoked: build access refused"
        } else {
            "revoked: build permission changed"
        };
        let valid = fresh.is_ok_and(|value| record["access_fingerprint"] == value.as_str());
        if !valid {
            let key = format!("administrator_host:{sid}");
            // Re-read first: a build call that rewrote the record meanwhile was admitted under
            // the access of now; the next pass checks its record.
            if store.get(&key).await?.as_ref() != Some(&record) {
                continue;
            }
            tracing::warn!(sid, reason, "authority changed: jobs revoked");
            // Saved before the broker is told, so a restart in between still revokes (#548).
            let mut record = record.clone();
            renewal::withdraw(&mut record, reason, at);
            store.put(&key, &record).await?;
            revoke(host, sid, record, at).await?;
            continue;
        }
        let identity = trusted(
            store.current_user_id(),
            sid,
            &record["access_fingerprint"],
            false,
        );
        let renewed = renewed_key(sid);
        let previous = store.get(&renewed).await?;
        if !renewal::due(previous.as_ref(), &record, at, &config) {
            continue;
        }
        let request = host.broker(
            "administrator_host_lease",
            &empty,
            sid,
            Some(identity),
            CancellationToken::new(),
        );
        let sent = tokio::time::timeout(Duration::from_secs(2), request).await;
        match &sent {
            // A lease that reached the broker sets the next due time; a failed one stays due.
            Ok(Ok(reply)) => {
                let updated = reply["output"]["updated"]
                    .as_u64()
                    .or_else(|| reply["updated"].as_u64())
                    .unwrap_or(1);
                store
                    .put(
                        &renewed,
                        &renewal::sent(&record, at, updated, previous.as_ref()),
                    )
                    .await?;
            }
            _ => tracing::warn!(sid, "renewal request failed"),
        }
    }
    // A pass slower than a fraction of the lease risks letting jobs lapse.
    if started.elapsed() > Duration::from_secs(crate::LEASE_SECONDS / 6) {
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::warn!(elapsed_ms, "job renewal pass was slow");
    }
    // A running App Default Save has no agent run behind it; it renews on its own terms.
    crate::app_defaults::renew(host).await
}

/// Tell the broker that the withdrawn `record` of session `sid` ended its jobs' permission.
/// True once the broker has confirmed; only then is the record dropped. Otherwise the next try
/// is saved in it, or, after a day of tries, it is given up.
async fn revoke(
    host: &dyn AdministrationHost,
    sid: &str,
    mut record: Value,
    at: u64,
) -> Result<bool> {
    use webagent_administration::renewal;
    let store = host.store();
    let mut identity = trusted(
        store.current_user_id(),
        sid,
        &record["access_fingerprint"],
        false,
    );
    identity["revoke_reason"] = record["revoke"]["reason"].clone();
    let empty = json!({});
    let request = host.broker(
        "administrator_host_revoke",
        &empty,
        sid,
        Some(identity),
        CancellationToken::new(),
    );
    let sent = tokio::time::timeout(Duration::from_secs(2), request).await;
    let confirmed = matches!(&sent, Ok(Ok(reply)) if reply["status"] == "success");
    let key = format!("administrator_host:{sid}");
    // A build call that rewrote the record meanwhile settled the revoke itself.
    if store.get(&key).await?.as_ref() != Some(&record) {
        return Ok(confirmed);
    }
    let again = !confirmed && renewal::revoke_failed(&mut record, at);
    if again {
        tracing::warn!(sid, "revoke not confirmed by the broker; tried again");
        store.put(&key, &record).await?;
    } else {
        if !confirmed {
            tracing::error!(sid, "revoke never confirmed by the broker; given up");
        }
        store.delete(&key).await?;
        store.delete(&renewed_key(sid)).await?;
    }
    Ok(confirmed)
}

/// Before a new build call of `sid` is registered: whether no revoke of its earlier jobs is
/// still owed. An owed one is sent first, so the new permission cannot carry those jobs on.
pub(crate) async fn settled(host: &dyn AdministrationHost, sid: &str) -> Result<bool> {
    let record = host
        .store()
        .get(&format!("administrator_host:{sid}"))
        .await?;
    match record.filter(webagent_administration::renewal::withdrawn) {
        Some(record) => revoke(host, sid, record, now()).await,
        None => Ok(true),
    }
}

/// Count broker jobs still leased to `sid`, renewing them as `renew_jobs` does. Changed
/// authority counts none; the next renewal pass revokes those jobs.
pub async fn session_jobs(host: &dyn AdministrationHost, sid: &str) -> Result<u64> {
    let store = host.store();
    let Some(record) = store.get(&format!("administrator_host:{sid}")).await? else {
        return Ok(0);
    };
    if webagent_administration::renewal::withdrawn(&record) {
        return Ok(0);
    }
    let (Some(run_id), Some(name)) = (record["run_id"].as_str(), record["tool_name"].as_str())
    else {
        return Ok(0);
    };
    let fresh = host.fingerprint(sid, run_id, name).await;
    if !fresh.is_ok_and(|value| record["access_fingerprint"] == value.as_str()) {
        return Ok(0);
    }
    let identity = trusted(
        store.current_user_id(),
        sid,
        &record["access_fingerprint"],
        false,
    );
    let empty = json!({});
    let request = host.broker(
        "administrator_host_lease",
        &empty,
        sid,
        Some(identity),
        CancellationToken::new(),
    );
    let reply = tokio::time::timeout(Duration::from_secs(2), request).await??;
    Ok(reply["output"]["updated"]
        .as_u64()
        .or_else(|| reply["updated"].as_u64())
        .unwrap_or(0))
}

/// Whether the caller opted into repository notices for this session and may run Git
/// without approval.
async fn watching(host: &dyn AdministrationHost, sid: &str) -> Result<Option<String>> {
    let Some(access) = host.access(sid, &[("git_tool", "git_control")]).await? else {
        return Ok(None);
    };
    // Notices are an opt-in observation, never an approval bypass for a caller whose
    // Git tool remains gated.
    let watching = access.admitted
        && access.settings["git_control"]["notify_repo_changes"] == true
        && access.permissions.first() == Some(&Permission::Auto);
    Ok(watching.then_some(access.agent))
}

/// Observe the 32 newest active sessions that opted in, and record a notice when the
/// repository snapshot changed.
pub fn repository_notices(
    host: &dyn AdministrationHost,
) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
    webagent_boundary::future(repository_notices_body(host))
}
async fn repository_notices_body(host: &dyn AdministrationHost) -> Result<()> {
    let store = host.store();
    // C7: the opt-in is an agent's ability setting, kept as a plain flag beside it. With no
    // agent opted in nothing is read or decrypted; otherwise only sessions of opted-in agents
    // are checked, each with its full access below. A failed read looks at every session.
    let agents = host.repository_notice_agents().await.unwrap_or(None);
    if agents
        .as_ref()
        .is_some_and(std::collections::HashSet::is_empty)
    {
        return Ok(());
    }
    let mut sessions = store.list("session:").await?;
    sessions.sort_by_key(|session| std::cmp::Reverse(session["created_at"].as_u64().unwrap_or(0)));
    let empty = json!({});
    for session in sessions
        .into_iter()
        .filter(|s| s["status"] == "active")
        .filter(|s| {
            agents.as_ref().is_none_or(|agents| {
                agents.contains(s["agent_id"].as_str().unwrap_or("shared_default"))
            })
        })
        .take(32)
    {
        let Some(sid) = session["id"]
            .as_str()
            .filter(|sid| uuid::Uuid::parse_str(sid).is_ok())
        else {
            continue;
        };
        if watching(host, sid).await?.is_none() {
            continue;
        }
        let watch = host.worker(
            "administrator_git_watch",
            &empty,
            sid,
            None,
            CancellationToken::new(),
        );
        let Ok(Ok(value)) = tokio::time::timeout(Duration::from_secs(5), watch).await else {
            continue;
        };
        if value["status"] != "success" {
            continue;
        }
        let snapshot = &value["output"];
        let key = format!("administrator_notice:{sid}");
        let old = store.get(&key).await?.unwrap_or_default();
        if old["snapshot_sha256"] == snapshot["snapshot_sha256"] {
            continue;
        }
        // Recheck after I/O: a revocation withdraws the observation.
        let Some(agent) = watching(host, sid).await? else {
            continue;
        };
        let notification = if snapshot["notify"] == true {
            "Repository has new uncommitted changes or unpublished commits. No action was taken."
        } else {
            ""
        };
        let notice = json!({"session_id":sid,"agent_id":agent,
            "snapshot_sha256":snapshot["snapshot_sha256"],"dirty":snapshot["dirty"],
            "ahead":snapshot["ahead"],"observed_at":now(),"notification":notification});
        host.record(
            Some(&agent),
            vec![(key, notice.clone())],
            sid,
            "repository_notice",
            &notice,
        )
        .await?;
    }
    Ok(())
}

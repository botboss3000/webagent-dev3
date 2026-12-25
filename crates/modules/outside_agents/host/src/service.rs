//! The clean-up of the connection tables while the API runs, and the end of the work that ended
//! connections left.
use anyhow::Result;
use std::time::Duration;
use webagent_app_state::App;

const TICK: Duration = Duration::from_secs(60);

/// Make the tables, then run the minute pass until the API stops. Until the tables are there no
/// connection can exist, so a failure here refuses outside agents and nothing else.
pub async fn service(app: App) {
    let mut ready = false;
    loop {
        if let Err(error) = turn(&app, &mut ready).await {
            tracing::warn!(%error, "Outside connection pass failed");
        }
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(TICK) => {}
        }
    }
}

async fn turn(app: &App, ready: &mut bool) -> Result<()> {
    if !*ready {
        crate::schema(&app.store.app_pool).await?;
        *ready = true;
    }
    let now = i64::try_from(webagent_host_core::now())?;
    crate::pass(&app.store, now).await?;
    crate::stop_ended(app).await
}

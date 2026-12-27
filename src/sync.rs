//! Background delivery of queued AniList progress and list-entry mutations.

use std::time::Duration;

use tracing::{info, warn};

use crate::{
    anilist::AniListError,
    db::{library, outbox, tokens},
    web::AppState,
};

const IDLE: Duration = Duration::from_secs(2);
const MAX_ATTEMPTS: i64 = 12;

pub async fn run(app: AppState) {
    loop {
        if let Err(e) = tick(&app).await {
            warn!(error = %e, "sync worker tick failed");
        }
        tokio::time::sleep(IDLE).await;
    }
}

async fn tick(app: &AppState) -> Result<(), String> {
    let jobs = app.db.call(|c| outbox::due(c, 8)).await.map_err(|e| e.to_string())?;
    if jobs.is_empty() {
        return Ok(());
    }

    for job in jobs {
        let user_id = job.user_id;
        let key = app.db.secrets();
        let token = app
            .db
            .call(move |c| tokens::get_valid_for_local(c, user_id, &key))
            .await
            .map_err(|e| e.to_string())?;
        let Some(token) = token else { continue };

        match deliver(app, &token.access_token, &job).await {
            Ok(()) => {
                app.db.call(move |c| outbox::complete(c, job.id)).await.map_err(|e| e.to_string())?;
            }
            Err(AniListError::Unauthorized) => {
                app.db
                    .call({
                        let access = token.access_token.clone();
                        let key = app.db.secrets();
                        move |c| tokens::clear(c, &access, &key)
                    })
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Err(e) => {
                let attempts = job.attempts + 1;
                let message = format!("{e:?}");
                let delay = retry_delay(&e, attempts);
                let retryable = !matches!(e, AniListError::Rejected(_));
                app.db
                    .call(move |c| {
                        if retryable && attempts < MAX_ATTEMPTS {
                            outbox::retry(c, job.id, attempts, delay, &message)
                        } else {
                            outbox::bury(c, job.id, &message)
                        }
                    })
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

async fn deliver(app: &AppState, token: &str, job: &outbox::Job) -> Result<(), AniListError> {
    if job.kind == "list_entry" {
        let status = job.status.as_deref().ok_or_else(|| AniListError::Rejected("list_entry job missing status".into()))?;
        let entry = app
            .anilist
            .save_entry(&app.anilist_config(), token, job.anilist_id, status, job.progress)
            .await?;
        info!(anilist_id = job.anilist_id, %status, user_id = job.user_id, "AniList list entry synced");
        let user_id = job.user_id;
        app.db
            .call({
                let entry = entry.clone();
                move |c| library::upsert(c, user_id, &entry)
            })
            .await
            .map_err(|e| AniListError::Unavailable(e.to_string()))?;
        return Ok(());
    }
    let progress = job.progress.unwrap_or(0);
    app.anilist.save_progress(&app.anilist_config(), token, job.anilist_id, progress).await?;
    info!(anilist_id = job.anilist_id, progress, user_id = job.user_id, "AniList progress synced");
    Ok(())
}

fn retry_delay(error: &AniListError, attempts: i64) -> i64 {
    if let AniListError::RateLimited { retry_after_secs: Some(secs) } = error {
        return (*secs as i64).clamp(1, 300);
    }
    (1i64 << attempts.min(6)).min(300)
}

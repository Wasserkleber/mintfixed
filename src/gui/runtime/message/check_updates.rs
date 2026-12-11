use super::{Message, MessageHandle};
use crate::gui::{App, request_counter::RequestID};
use mint_lib::{
    built_info,
    update::{self, GitHubRelease},
};
use semver::Version;

#[derive(Debug, Default)]
pub(in crate::gui) struct ReleaseStatus {
    pub stable: Option<GitHubRelease>,
    pub beta: Option<GitHubRelease>,
    pub stable_new: bool,
    pub beta_new: bool,
    pub development: bool,
    pub uncertain: bool,
}

// Release tags use mintfixed_2.1, mintfixed_2.1.1 and mintfixed_2.1-beta.
fn version(tag: &str) -> Option<Version> {
    let raw = tag.strip_prefix("mintfixed_")?.replace('_', "-");
    let (core, suffix) = raw
        .split_once('-')
        .map_or((raw.as_str(), None), |(a, b)| (a, Some(b)));
    let mut normalized = core.to_owned();
    if core.split('.').count() == 2 {
        normalized.push_str(".0");
    }
    if let Some(suffix) = suffix {
        normalized.push('-');
        normalized.push_str(suffix);
    }
    Version::parse(&normalized).ok()
}

fn is_beta(version: &Version) -> bool {
    let pre = version.pre.as_str();
    pre == "beta"
        || pre
            .strip_prefix("beta.")
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

fn choose(releases: Vec<GitHubRelease>) -> ReleaseStatus {
    let mut result = ReleaseStatus::default();
    for release in releases {
        let Some(v) = version(&release.tag_name) else {
            continue;
        };
        if release.draft || (!release.prerelease && !v.pre.is_empty()) {
            continue;
        }
        if release.prerelease && !is_beta(&v) {
            continue;
        }
        let slot = if release.prerelease {
            &mut result.beta
        } else {
            &mut result.stable
        };
        if slot
            .as_ref()
            .and_then(|r| version(&r.tag_name))
            .is_none_or(|old| v > old)
        {
            *slot = Some(release);
        }
    }
    result
}

fn is_development(modified: bool, distance: Option<u64>, base_tag: Option<&str>) -> bool {
    modified || distance != Some(0) || base_tag.and_then(version).is_none()
}

fn development_build() -> bool {
    is_development(
        built_info::MODIFIED,
        built_info::COMMITS_SINCE_TAG,
        built_info::BASE_TAG,
    )
}

#[derive(Debug, PartialEq, Eq)]
enum Candidate {
    NotNew,
    New,
    VerifyCommit,
}

fn candidate(installed: Option<&Version>, release: &Version, development: bool) -> Candidate {
    if installed.is_some_and(|v| release <= v) {
        Candidate::NotNew
    } else if development || installed.is_none() {
        Candidate::VerifyCommit
    } else {
        Candidate::New
    }
}

fn beta_is_relevant(status: &ReleaseStatus) -> bool {
    status.beta.as_ref().and_then(|r| version(&r.tag_name))
        > status.stable.as_ref().and_then(|r| version(&r.tag_name))
}

async fn is_new(
    client: &reqwest::Client,
    release: &GitHubRelease,
    development: bool,
) -> Result<bool, String> {
    let installed = built_info::BASE_TAG.and_then(version);
    let release_version = version(&release.tag_name).ok_or("Invalid release version")?;
    match candidate(installed.as_ref(), &release_version, development) {
        Candidate::NotNew => Ok(false),
        Candidate::New => Ok(true),
        Candidate::VerifyCommit => {
            let sha = built_info::COMMIT_SHA.ok_or("Unknown installed commit")?;
            update::installed_is_behind(client, &release.tag_name, sha).await
        }
    }
}

async fn fetch() -> Result<ReleaseStatus, String> {
    let client = update::client()?;
    let mut result = choose(update::get_releases(&client).await?);
    if result.stable.is_none() && result.beta.is_none() {
        return Err("No recognized Mintfixed releases found".into());
    }
    result.development = development_build();
    if let Some(release) = &result.stable {
        match is_new(&client, release, result.development).await {
            Ok(value) => result.stable_new = value,
            Err(_) => result.uncertain = true,
        }
    }
    // Never promote a beta older than (or equal to) the latest stable.
    if let Some(release) = &result.beta
        && beta_is_relevant(&result)
    {
        match is_new(&client, release, result.development).await {
            Ok(value) => result.beta_new = value,
            Err(_) => result.uncertain = true,
        }
    }
    Ok(result)
}

#[derive(Debug)]
pub struct CheckUpdates {
    rid: RequestID,
    result: Result<ReleaseStatus, String>,
}

impl CheckUpdates {
    pub fn send(app: &mut App, ctx: &egui::Context) {
        if app.update_state.check_updates_rid.is_some() {
            return;
        }
        let rid = app.request_counter.next();
        let tx = app.tx.clone();
        let ctx = ctx.clone();
        let handle = tokio::spawn(async move {
            let result = fetch().await;
            let _ = tx.send(Message::CheckUpdates(Self { rid, result })).await;
            ctx.request_repaint();
        });
        app.update_state.check_updates_rid = Some(MessageHandle {
            rid,
            handle,
            state: (),
        });
    }

    pub(super) fn receive(self, app: &mut App) {
        if Some(self.rid) != app.update_state.check_updates_rid.as_ref().map(|r| r.rid) {
            return;
        }
        app.update_state.check_updates_rid = None;
        apply_result(&mut app.update_state, self.result);
    }
}

fn apply_result(state: &mut crate::gui::UpdateUiState, result: Result<ReleaseStatus, String>) {
    state.last_checked = Some(std::time::SystemTime::now());
    match result {
        Ok(status) => {
            let notify = state.prefs.should_notify(&status);
            state.pending_popup = notify && (!state.startup_checked || state.pending_popup);
            state.status = Some(status);
            state.error = None;
        }
        Err(error) => {
            tracing::warn!(%error, "Mintfixed update check failed");
            state.error = Some(error);
            state.status = None;
            state.pending_popup = false;
        }
    }
    state.startup_checked = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    fn release(tag: &str, prerelease: bool) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.into(),
            prerelease,
            draft: false,
        }
    }
    #[test]
    fn mintfixed_tags_and_order() {
        assert_eq!(version("mintfixed_2.1"), version("mintfixed_2.1.0"));
        assert!(version("mintfixed_2.2-beta") > version("mintfixed_2.1.1"));
        assert!(version("mintfixed_2.2") > version("mintfixed_2.2-beta"));
        assert!(version("mintfixed_2.1_beta").is_some());
        assert!(version("v0.2.10").is_none());
    }
    #[test]
    fn picks_stable_and_beta_independently() {
        let mut draft = release("mintfixed_9.0", false);
        draft.draft = true;
        let s = choose(vec![
            release("mintfixed_2.0", false),
            release("mintfixed_2.2-beta", true),
            release("mintfixed_2.1.1", false),
            draft,
            release("mintfixed_3.0-rc", true),
        ]);
        assert_eq!(s.stable.unwrap().tag_name, "mintfixed_2.1.1");
        assert_eq!(s.beta.unwrap().tag_name, "mintfixed_2.2-beta");
    }

    #[test]
    fn rejects_invalid_and_mismatched_release_channels() {
        let s = choose(vec![
            release("mintfixed_8.0-beta", false),
            release("mintfixed_9.0", true),
            release("mintfixed_10.0-betaish", true),
            release("mintfixed_bad", false),
            release("v99.0.0", false),
        ]);
        assert!(s.stable.is_none());
        assert!(s.beta.is_none());
        assert!(version("mintfixed_2.2-beta.2") > version("mintfixed_2.2-beta.1"));
    }

    #[test]
    fn stale_betas_are_not_recommended() {
        let s = choose(vec![
            release("mintfixed_2.2", false),
            release("mintfixed_2.2-beta", true),
        ]);
        assert!(!beta_is_relevant(&s));
        let s = choose(vec![
            release("mintfixed_2.2", false),
            release("mintfixed_2.3-beta", true),
        ]);
        assert!(beta_is_relevant(&s));
        assert!(beta_is_relevant(&choose(vec![release(
            "mintfixed_2.3-beta",
            true
        )])));
    }

    #[test]
    fn development_builds_require_verified_ancestry_for_newer_versions() {
        assert!(!is_development(false, Some(0), Some("mintfixed_2.1.1")));
        assert!(is_development(true, Some(0), Some("mintfixed_2.1.1")));
        assert!(is_development(false, Some(25), Some("mintfixed_2.1.1")));
        assert!(is_development(false, None, None));
        let old = version("mintfixed_2.1.1").unwrap();
        let new = version("mintfixed_2.2").unwrap();
        assert_eq!(candidate(Some(&old), &new, false), Candidate::New);
        assert_eq!(candidate(Some(&old), &new, true), Candidate::VerifyCommit);
        assert_eq!(candidate(Some(&old), &old, true), Candidate::NotNew);
        assert_eq!(candidate(Some(&new), &old, true), Candidate::NotNew);
        assert_eq!(candidate(None, &new, true), Candidate::VerifyCommit);
    }

    #[test]
    fn stable_promotion_is_new_but_stable_to_same_beta_is_not() {
        let beta = version("mintfixed_2.2-beta").unwrap();
        let stable = version("mintfixed_2.2").unwrap();
        assert_eq!(candidate(Some(&beta), &stable, false), Candidate::New);
        assert_eq!(candidate(Some(&stable), &beta, false), Candidate::NotNew);
    }

    fn stable_update() -> ReleaseStatus {
        ReleaseStatus {
            stable: Some(release("mintfixed_2.2", false)),
            stable_new: true,
            ..Default::default()
        }
    }

    #[test]
    fn check_updates_network_failure_clears_stale_status_and_pending_notice() {
        let mut state = crate::gui::UpdateUiState::default();
        apply_result(&mut state, Ok(stable_update()));
        assert!(state.pending_popup);
        apply_result(&mut state, Err("network unavailable".into()));
        assert_eq!(state.error.as_deref(), Some("network unavailable"));
        assert!(state.status.is_none());
        assert!(!state.pending_popup);
        assert!(state.last_checked.is_some());
        apply_result(&mut state, Ok(stable_update()));
        assert!(state.error.is_none());
        assert!(!state.pending_popup); // Manual retry, not another startup popup.
    }

    #[test]
    fn check_updates_respects_channels_and_ignored_versions() {
        let mut state = crate::gui::UpdateUiState::default();
        state.prefs.ignored.insert("mintfixed_2.2".into());
        apply_result(&mut state, Ok(stable_update()));
        assert!(!state.pending_popup);
        let mut state = crate::gui::UpdateUiState::default();
        let beta = || ReleaseStatus {
            beta: Some(release("mintfixed_2.3-beta", true)),
            beta_new: true,
            ..Default::default()
        };
        apply_result(&mut state, Ok(beta()));
        assert!(state.pending_popup);
        let mut state = crate::gui::UpdateUiState::default();
        state.prefs.beta_popup = false;
        apply_result(&mut state, Ok(beta()));
        assert!(!state.pending_popup);
    }
}

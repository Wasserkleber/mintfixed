//! Published Mintfixed release metadata. No executable replacement is performed.
use std::time::Duration;

const API: &str = "https://api.github.com/repos/Wasserkleber/mintfixed";

#[derive(Debug, Clone, serde::Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    pub prerelease: bool,
    pub draft: bool,
}

impl GitHubRelease {
    pub fn url(&self) -> String {
        format!(
            "https://github.com/Wasserkleber/mintfixed/releases/tag/{}",
            self.tag_name
        )
    }
}

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("mintfixed-update-check")
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())
}

pub async fn get_releases(client: &reqwest::Client) -> Result<Vec<GitHubRelease>, String> {
    let mut releases = Vec::new();
    for page in 1..=5 {
        let batch = client
            .get(format!("{API}/releases?per_page=100&page={page}"))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| error.to_string())?
            .json::<Vec<GitHubRelease>>()
            .await
            .map_err(|error| error.to_string())?;
        let done = batch.len() < 100;
        releases.extend(batch.into_iter().filter(|release| !release.draft));
        if done {
            return Ok(releases);
        }
    }
    Err("Release history exceeds the update check limit".into())
}

/// Compare a published tag with the exact installed commit. `behind` means the
/// installed commit is an ancestor of the release, never the reverse.
pub async fn installed_is_behind(
    client: &reqwest::Client,
    tag: &str,
    sha: &str,
) -> Result<bool, String> {
    #[derive(serde::Deserialize)]
    struct Comparison {
        status: String,
    }
    let result = client
        .get(format!("{API}/compare/{tag}...{sha}"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?
        .json::<Comparison>()
        .await
        .map_err(|error| error.to_string())?;
    comparison_is_behind(&result.status)
}

fn comparison_is_behind(status: &str) -> Result<bool, String> {
    match status {
        "behind" => Ok(true),
        "ahead" | "identical" => Ok(false),
        "diverged" => Err("Installed build and release have diverged".into()),
        _ => Err("Unexpected GitHub comparison status".into()),
    }
}

#[cfg(test)]
mod check_updates_tests {
    use super::*;

    #[test]
    fn comparison_only_recommends_a_verified_descendant() {
        assert_eq!(comparison_is_behind("behind"), Ok(true));
        assert_eq!(comparison_is_behind("ahead"), Ok(false));
        assert_eq!(comparison_is_behind("identical"), Ok(false));
        assert!(comparison_is_behind("diverged").is_err());
        assert!(comparison_is_behind("unknown").is_err());
    }
}

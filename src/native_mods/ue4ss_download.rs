//! Download a UE4SS release from its GitHub project and import it as the library.
//!
//! Nothing here authorizes anything. The zip is unpacked into a scratch folder with every entry
//! checked, then handed to `ue4ss::import_library`, which copies the library into Mintfixed's
//! data folder and returns its tree hash. The user must still review and trust that hash before
//! an install stages the library, exactly as with a folder picked by hand.
use std::collections::HashSet;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path};
use std::time::Duration;

use serde::Deserialize;

use super::ue4ss::{self, Imported};

const REPO_API: &str = "https://api.github.com/repos/UE4SS-RE/RE-UE4SS";
/// The only place an asset may be downloaded from. GitHub then redirects to its own CDN.
const DOWNLOAD_PREFIX: &str = "https://github.com/UE4SS-RE/RE-UE4SS/releases/download/";
/// The rolling pre-release most games need. Its zip is replaced upstream, so its hash is never
/// known in advance: the user reviews whatever was downloaded.
const EXPERIMENTAL_TAG: &str = "experimental-latest";

/// A release zip is about 20 MB; this only stops a runaway download.
pub const MAX_DOWNLOAD: u64 = 128 * 1024 * 1024;
pub const MAX_UNPACKED: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 5_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    /// The rolling `experimental-latest` pre-release.
    #[default]
    Experimental,
    /// The newest release that is not a pre-release.
    Stable,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Channel::Experimental, Channel::Stable];

    pub fn label(self) -> &'static str {
        match self {
            Channel::Experimental => "Experimental",
            Channel::Stable => "Stable",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Channel::Experimental => {
                "experimental-latest: the rolling build most current games need. It changes upstream, so every download is reviewed again."
            }
            Channel::Stable => {
                "The newest release that is not a pre-release. It can be much older and may not support newer Unreal versions."
            }
        }
    }

    fn api_path(self) -> String {
        match self {
            Channel::Experimental => format!("{REPO_API}/releases/tags/{EXPERIMENTAL_TAG}"),
            Channel::Stable => format!("{REPO_API}/releases/latest"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
}

/// What was fetched and imported, for the status line.
#[derive(Debug)]
pub struct Downloaded {
    pub tag: String,
    pub asset: String,
    pub imported: Imported,
}

/// The player zip of a release: `UE4SS_v….zip`, never the `zDEV-` developer build (which opens a
/// debug console and ships extra mods and symbols). An odd release layout is an error, not a guess.
fn pick_asset(release: &Release) -> Result<&Asset, String> {
    let mut found = release.assets.iter().filter(|a| {
        let name = a.name.to_ascii_lowercase();
        name.ends_with(".zip") && name.starts_with("ue4ss") && !name.contains("zdev")
    });
    let asset = found
        .next()
        .ok_or_else(|| format!("release {} has no UE4SS player zip", release.tag_name))?;
    if found.next().is_some() {
        return Err(format!(
            "release {} has several UE4SS player zips; refusing to guess",
            release.tag_name
        ));
    }
    if !asset.browser_download_url.starts_with(DOWNLOAD_PREFIX) {
        return Err(format!(
            "{} is not hosted by the UE4SS project",
            asset.browser_download_url
        ));
    }
    if asset.size == 0 || asset.size > MAX_DOWNLOAD {
        return Err(format!("{} has an unreasonable size", asset.name));
    }
    Ok(asset)
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("mintfixed-ue4ss-download")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())
}

async fn fetch_release(client: &reqwest::Client, channel: Channel) -> Result<Release, String> {
    client
        .get(channel.api_path())
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("cannot read the UE4SS release list: {e}"))?
        .json::<Release>()
        .await
        .map_err(|e| format!("unexpected answer from GitHub: {e}"))
}

async fn fetch_bytes(client: &reqwest::Client, asset: &Asset) -> Result<Vec<u8>, String> {
    let mut response = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("download failed: {e}"))?;
    if response.content_length().is_some_and(|n| n > MAX_DOWNLOAD) {
        return Err("the download is larger than allowed".into());
    }
    let mut bytes = Vec::with_capacity(asset.size.min(MAX_DOWNLOAD) as usize);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("download failed: {e}"))?
    {
        if bytes.len() as u64 + chunk.len() as u64 > MAX_DOWNLOAD {
            return Err("the download is larger than allowed".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() as u64 != asset.size {
        return Err(format!(
            "the download is incomplete ({} of {} bytes)",
            bytes.len(),
            asset.size
        ));
    }
    Ok(bytes)
}

/// Unpack a zip into an empty folder. Every entry is checked: no path leaves `dest`, no symlinks,
/// no names that differ only by case (they would overwrite each other on Windows), and the real
/// bytes written, not the sizes the archive claims, are counted against `max_total`.
pub fn extract_zip(bytes: &[u8], dest: &Path, max_total: u64) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("not a valid zip file: {e}"))?;
    if archive.len() > MAX_ENTRIES {
        return Err("the zip has too many entries".into());
    }
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("cannot read zip entry {i}: {e}"))?;
        let raw = entry.name().to_owned();
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("zip entry {raw:?} leaves the folder"))?;
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("zip entry {raw:?} has an unusual path"));
        }
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(format!("zip entry {raw:?} is a symbolic link"));
        }
        let key = rel.to_string_lossy().to_ascii_uppercase();
        if !seen.insert(key) {
            return Err(format!(
                "zip entry {raw:?} appears twice (names differ only by case)"
            ));
        }
        let to = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = std::fs::File::create(&to).map_err(|e| e.to_string())?;
        let room = max_total.saturating_sub(total);
        let written = std::io::copy(&mut entry.by_ref().take(room + 1), &mut out)
            .map_err(|e| format!("cannot unpack {raw:?}: {e}"))?;
        out.flush().map_err(|e| e.to_string())?;
        total += written;
        if total > max_total {
            return Err("the zip unpacks to more than allowed".into());
        }
    }
    Ok(())
}

/// Download the channel's player zip, unpack it in a scratch folder next to the library and
/// import it. The scratch folder is always removed.
pub async fn download_and_import(
    channel: Channel,
    data_dir: std::path::PathBuf,
) -> Result<Downloaded, String> {
    let client = client()?;
    let release = fetch_release(&client, channel).await?;
    let asset = pick_asset(&release)?;
    let bytes = fetch_bytes(&client, asset).await?;
    let (tag, name) = (release.tag_name.clone(), asset.name.clone());
    let imported = tokio::task::spawn_blocking(move || -> Result<Imported, String> {
        let parent = ue4ss::library_dir(&data_dir)
            .parent()
            .map(Path::to_path_buf)
            .ok_or("no library folder")?;
        std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
        let scratch = tempfile::Builder::new()
            .prefix("download-")
            .tempdir_in(&parent)
            .map_err(|e| format!("cannot create a scratch folder: {e}"))?;
        extract_zip(&bytes, scratch.path(), MAX_UNPACKED)?;
        ue4ss::import_library(scratch.path(), &data_dir)
    })
    .await
    .map_err(|e| format!("download task failed: {e}"))??;
    Ok(Downloaded {
        tag,
        asset: name,
        imported,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn asset(name: &str, url_tail: &str, size: u64) -> Asset {
        Asset {
            name: name.into(),
            size,
            browser_download_url: format!("{DOWNLOAD_PREFIX}{url_tail}"),
        }
    }

    fn release(assets: Vec<Asset>) -> Release {
        Release {
            tag_name: "experimental-latest".into(),
            assets,
        }
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn picks_the_player_zip_not_the_developer_one() {
        let r = release(vec![
            asset("zDEV-UE4SS_v3.0.1-1.zip", "t/zDEV-UE4SS_v3.0.1-1.zip", 10),
            asset("UE4SS_v3.0.1-1.zip", "t/UE4SS_v3.0.1-1.zip", 10),
            asset("notes.txt", "t/notes.txt", 10),
        ]);
        assert_eq!(pick_asset(&r).unwrap().name, "UE4SS_v3.0.1-1.zip");
    }

    #[test]
    fn refuses_odd_releases() {
        assert!(pick_asset(&release(vec![])).is_err());
        let two = release(vec![
            asset("UE4SS_a.zip", "t/UE4SS_a.zip", 10),
            asset("UE4SS_b.zip", "t/UE4SS_b.zip", 10),
        ]);
        assert!(pick_asset(&two).unwrap_err().contains("several"));
        let mut foreign = asset("UE4SS_a.zip", "t/UE4SS_a.zip", 10);
        foreign.browser_download_url = "https://evil.example/UE4SS_a.zip".into();
        assert!(pick_asset(&release(vec![foreign])).is_err());
        let huge = release(vec![asset(
            "UE4SS_a.zip",
            "t/UE4SS_a.zip",
            MAX_DOWNLOAD + 1,
        )]);
        assert!(pick_asset(&huge).is_err());
        let empty = release(vec![asset("UE4SS_a.zip", "t/UE4SS_a.zip", 0)]);
        assert!(pick_asset(&empty).is_err());
    }

    #[test]
    fn release_json_parses() {
        let json = r#"{"tag_name":"v3.0.1","assets":[{"name":"UE4SS_v3.0.1.zip","size":5,
            "browser_download_url":"https://github.com/UE4SS-RE/RE-UE4SS/releases/download/v3.0.1/UE4SS_v3.0.1.zip",
            "extra":1}],"other":true}"#;
        let r: Release = serde_json::from_str(json).unwrap();
        assert_eq!(pick_asset(&r).unwrap().size, 5);
    }

    #[test]
    fn unpacks_and_imports_a_release_layout() {
        let zip = make_zip(&[
            ("dwmapi.dll", b"proxy"),
            ("ue4ss/UE4SS.dll", b"runtime"),
            ("ue4ss/UE4SS-settings.ini", b"[Overrides]"),
            ("ue4ss/Mods/Sample/enabled.txt", b""),
            ("ue4ss/UE4SS.log", b"log"),
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("unpacked");
        std::fs::create_dir(&dest).unwrap();
        extract_zip(&zip, &dest, MAX_UNPACKED).unwrap();
        let data = tmp.path().join("data");
        let imported = ue4ss::import_library(&dest, &data).unwrap();
        let paths: Vec<&str> = imported.files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, ["UE4SS-settings.ini", "UE4SS.dll"]);
    }

    #[test]
    fn refuses_paths_that_leave_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("u");
        std::fs::create_dir(&dest).unwrap();
        for name in ["../evil.dll", "/abs.dll", "a/../../evil.dll"] {
            let zip = make_zip(&[(name, b"x")]);
            assert!(extract_zip(&zip, &dest, MAX_UNPACKED).is_err(), "{name}");
        }
        assert!(!tmp.path().join("evil.dll").exists());
    }

    #[test]
    fn refuses_symlinks_and_case_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("u");
        std::fs::create_dir(&dest).unwrap();
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        w.add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        let link = w.finish().unwrap().into_inner();
        assert!(
            extract_zip(&link, &dest, MAX_UNPACKED)
                .unwrap_err()
                .contains("symbolic")
        );

        let dup = make_zip(&[("ue4ss/UE4SS.dll", b"a"), ("ue4ss/ue4ss.DLL", b"b")]);
        assert!(
            extract_zip(&dup, &dest, MAX_UNPACKED)
                .unwrap_err()
                .contains("twice")
        );
    }

    #[test]
    fn counts_real_bytes_against_the_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("u");
        std::fs::create_dir(&dest).unwrap();
        let zip = make_zip(&[("a.bin", &[7u8; 4096])]);
        assert!(extract_zip(&zip, &dest, 4096).is_ok());
        let dest2 = tmp.path().join("u2");
        std::fs::create_dir(&dest2).unwrap();
        assert!(
            extract_zip(&zip, &dest2, 4095)
                .unwrap_err()
                .contains("more than allowed")
        );
        assert!(extract_zip(b"not a zip", &dest2, 10).is_err());
    }
}

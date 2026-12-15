// Mechanical source extraction from src/integrate.rs; no algorithm changes.
use super::*;

pub(super) fn supported_registry_asset_path(path: &str) -> bool {
    // The generic Unreal converter maps *any* project/Content to /Game.
    // DRG can only mount its own project content and engine/plugin content.
    let Some((root, _)) = path.split_once('/') else {
        return false;
    };
    (root.eq_ignore_ascii_case("FSD") || root.eq_ignore_ascii_case("Engine"))
        && uasset_utils::paths::pak_path_to_game_path(PakPath::new(path)).is_some()
}

/// Check the mounted index independently of asset parsing, cache hits, and sidecars.
/// Choose a deterministic representative when an archive contains multiple bad paths.
pub(super) fn invalid_package_path<'a>(
    paths: impl IntoIterator<Item = &'a uasset_utils::paths::PakPathBuf>,
) -> Option<&'a uasset_utils::paths::PakPathBuf> {
    paths
        .into_iter()
        .filter(|path| {
            path.extension().is_some_and(|ext| {
                ["uasset", "umap", "uexp", "ubulk", "uptnl"]
                    .iter()
                    .any(|known| ext.eq_ignore_ascii_case(known))
            }) && !supported_registry_asset_path(path.with_extension("").as_str())
        })
        .min_by(|a, b| a.as_str().cmp(b.as_str()))
}

#[cfg(test)]
mod pak_asset_path_tests {
    use super::supported_registry_asset_path;

    #[test]
    fn malformed_enemy_cull_path_is_rejected() {
        assert!(!supported_registry_asset_path(
            "FSD/Jellyfish/ENE_Jelly_Spawn_Child"
        ));
    }

    #[test]
    fn valid_drg_asset_path_is_accepted() {
        assert!(supported_registry_asset_path(
            "FSD/Content/Enemies/Jellyfish/ENE_Jelly_Spawn_Child"
        ));
    }

    #[test]
    fn foreign_game_content_is_not_drg_content() {
        for path in [
            "RogueCore/Content/Character/Reclaimers/Icons/Icon_Reclaimer_Falconeer",
            "roguecore/content/Test",
            "OtherGame/Content/Test",
        ] {
            assert!(!supported_registry_asset_path(path), "{path}");
        }
        assert!(supported_registry_asset_path("fsd/content/Test"));
        assert!(supported_registry_asset_path(
            "Engine/Plugins/Runtime/TestPlugin/Content/Assets/Test"
        ));
    }

    #[test]
    fn invalid_package_paths_are_found_without_parsing_or_a_sidecar() {
        use super::invalid_package_path;
        use uasset_utils::paths::PakPath;

        let files = [
            "FSD/Content/Good.uasset",
            "Engine/Content/Good.uexp",
            "RogueCore/Content/Z.uasset",
            "RogueCore/Content/A.UMAP",
            "readme.txt",
        ]
        .map(|path| PakPath::new(path).to_path_buf());
        assert_eq!(
            invalid_package_path(&files).map(|path| path.as_str()),
            Some("RogueCore/Content/A.UMAP")
        );
        assert!(invalid_package_path(&files[..2]).is_none());
    }

    #[test]
    fn engine_content_paths_remain_supported() {
        assert!(supported_registry_asset_path(
            "Engine/Content/EngineMaterials/DefaultMaterial"
        ));
    }
}

//! Fallback fonts for scripts egui's bundled fonts lack, so Chinese, Japanese and Korean mod
//! names and descriptions don't show as boxes. Nothing is bundled: the fonts come from the
//! operating system, and a missing one is skipped.

use egui::epaint::text::{FontData, FontInsert, FontPriority, InsertFontFamily};
use std::path::PathBuf;

/// Load the system CJK fonts on a worker, then add them as the lowest-priority fallback of
/// both families. The files are large (Microsoft YaHei is about 19 MB), so startup does not
/// wait for them; text drawn before they arrive shows boxes for a frame at most.
pub(super) fn install_cjk_fallbacks(ctx: &egui::Context) {
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("cjk-fonts".into())
        .spawn(move || {
            let mut added = false;
            for (name, path) in candidates() {
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                ctx.add_font(FontInsert {
                    name: name.to_owned(),
                    // Index 0 is the regular face of every collection listed below.
                    data: FontData {
                        font: bytes.into(),
                        index: 0,
                        tweak: Default::default(),
                    },
                    families: [egui::FontFamily::Proportional, egui::FontFamily::Monospace]
                        .into_iter()
                        .map(|family| InsertFontFamily {
                            family,
                            priority: FontPriority::Lowest,
                        })
                        .collect(),
                });
                tracing::debug!(font = name, path = %path.display(), "added CJK fallback font");
                added = true;
            }
            if added {
                ctx.request_repaint();
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start loading CJK fallback fonts");
    }
}

/// System fonts to try, by script. Each script stops at the first file found.
fn candidates() -> Vec<(&'static str, PathBuf)> {
    let mut found = Vec::new();
    for group in groups() {
        if let Some(choice) = group.into_iter().find(|(_, path)| path.is_file()) {
            found.push(choice);
        }
    }
    found
}

#[cfg(windows)]
fn groups() -> Vec<Vec<(&'static str, PathBuf)>> {
    let fonts = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    vec![
        // Chinese; also covers Japanese kana and kanji (drawn in Chinese forms).
        vec![
            ("Microsoft YaHei", fonts.join("msyh.ttc")),
            ("SimSun", fonts.join("simsun.ttc")),
            ("Microsoft JhengHei", fonts.join("msjh.ttc")),
            ("SimHei", fonts.join("simhei.ttf")),
        ],
        // Korean Hangul.
        vec![("Malgun Gothic", fonts.join("malgun.ttf"))],
    ]
}

#[cfg(not(windows))]
fn groups() -> Vec<Vec<(&'static str, PathBuf)>> {
    // Noto Sans CJK covers all three scripts; its package path differs by distribution.
    // WenQuanYi Micro Hei is the last resort.
    let noto = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/OTF/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        // macOS.
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
    ];
    vec![
        noto.into_iter()
            .map(|path| ("CJK fallback", PathBuf::from(path)))
            .collect(),
    ]
}

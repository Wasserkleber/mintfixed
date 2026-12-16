//! Local mod name actions. Keep filesystem paths out of the browser opener.
use super::Drag;
use std::path::{Path, PathBuf};

impl Drag {
    pub(in crate::gui) fn is_local_mod_path(spec: &str) -> bool {
        // A missing local file has no FileProvider metadata, so also recognize
        // absolute paths and local archive extensions without checking existence.
        if spec.is_empty() || spec.contains("://") {
            return false;
        }
        let path = Path::new(spec);
        path.is_absolute()
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("pak")
                        || ext.eq_ignore_ascii_case("zip")
                        || ext.eq_ignore_ascii_case("lua")
                        || ext.eq_ignore_ascii_case("dll")
                })
            || path.exists()
    }
}

fn absolute_path(spec: &str) -> PathBuf {
    std::path::absolute(spec).unwrap_or_else(|_| PathBuf::from(spec))
}

/// Strip Windows verbatim prefixes for display only; never change the stored path.
fn display_local_path(source: &str) -> String {
    if let Some(path) = source.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{path}")
    } else if let Some(path) = source.strip_prefix(r"\\?\")
        && path.as_bytes().get(1) == Some(&b':')
    {
        path.to_owned()
    } else {
        source.to_owned()
    }
}

// The tooltip describes what clicking the name actually does. A missing
// file can still have a folder that can be opened by reveal().
fn local_name_hint(path: &Path, selecting: bool) -> (&'static str, Option<&'static str>) {
    let exists = path.is_file();
    if selecting {
        return (
            "Select (Shift+click for range)",
            (!exists).then_some("File unavailable"),
        );
    }
    if exists {
        ("Open file location", None)
    } else if path.parent().is_some_and(|parent| parent.is_dir()) {
        ("Open folder", Some("File unavailable"))
    } else {
        ("Open folder", Some("File and folder unavailable"))
    }
}

pub(super) fn decorate_name(
    response: egui::Response,
    spec: &str,
    selecting: bool,
) -> egui::Response {
    response.on_hover_ui(|ui| {
        let path = absolute_path(spec);
        let (action, warning) = local_name_hint(&path, selecting);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.weak(if crate::bitfix::is_patch_url(spec) {
                "Local Lua script"
            } else {
                "Local mod"
            });
            ui.weak("|");
            ui.colored_label(ui.visuals().hyperlink_color, action);
            if let Some(warning) = warning {
                ui.weak("|");
                ui.colored_label(ui.visuals().warn_fg_color, warning);
            }
        });
        ui.label(display_local_path(&path.to_string_lossy()));
    })
}

impl Drag {
    /// Append local actions to the mod row's existing context menu.
    pub(in crate::gui) fn local_name_menu(ui: &mut egui::Ui, spec: &str) {
        if !Self::is_local_mod_path(spec) {
            return;
        }
        if ui.button("Open file location").clicked() {
            reveal(spec);
            ui.close_menu();
        }
        if ui.button("Copy file path").clicked() {
            ui.ctx()
                .copy_text(absolute_path(spec).to_string_lossy().into_owned());
            crate::gui::LastAction::queue_success(ui.ctx(), "File path copied to clipboard".into());
            ui.close_menu();
        }
    }
}

pub(super) fn reveal(spec: &str) {
    let path = absolute_path(spec);
    // D-Bus and desktop launchers can block; never run them on the GUI thread.
    let _worker = std::thread::spawn(move || {
        if path.is_file() && try_select_file(&path) {
            return;
        }
        if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
            if let Err(error) = opener::open(parent) {
                tracing::warn!(path = %path.display(), %error, "Could not open local mod folder");
            }
        } else {
            tracing::warn!(path = %path.display(), "Local mod folder does not exist");
        }
    });
}

#[cfg(target_os = "windows")]
fn try_select_file(path: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    // Explorer expects /select,"path" as a single command-line fragment.
    // Windows file names cannot contain a double quote.
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .is_ok()
}

#[cfg(target_os = "linux")]
fn try_select_file(path: &Path) -> bool {
    // FileManager1.ShowItems selects the file on compatible Linux desktops.
    // dbus-send is optional; the caller falls back to opening the parent folder.
    let Ok(uri) = url::Url::from_file_path(path) else {
        return false;
    };
    // dbus-send uses commas to separate array entries.
    let arg = format!("array:string:{}", uri.as_str().replace(',', "%2C"));
    std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=1500",
            "--dest=org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(arg)
        .arg("string:")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(target_os = "macos")]
fn try_select_file(path: &Path) -> bool {
    std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn try_select_file(_path: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_name_hint_distinguishes_files_folders_and_selection() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.pak");
        std::fs::write(&file, b"test").unwrap();
        assert_eq!(local_name_hint(&file, false), ("Open file location", None));
        assert_eq!(
            local_name_hint(&file, true),
            ("Select (Shift+click for range)", None)
        );
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            local_name_hint(&file, false),
            ("Open folder", Some("File unavailable"))
        );
        assert_eq!(
            local_name_hint(&file, true),
            ("Select (Shift+click for range)", Some("File unavailable"))
        );
        assert_eq!(
            local_name_hint(&dir.path().join("missing/test.pak"), false),
            ("Open folder", Some("File and folder unavailable"))
        );
    }

    #[test]
    fn local_paths_are_recognized_even_when_missing() {
        assert!(Drag::is_local_mod_path("missing/mod.pak"));
        assert!(Drag::is_local_mod_path("missing/mod.ZIP"));
        assert!(Drag::is_local_mod_path(r"C:\Mods\Missing.PAK"));
        assert!(Drag::is_local_mod_path("missing/fix.lua"));
        assert!(Drag::is_local_mod_path("missing/mod.DLL"));
        assert!(Drag::is_local_mod_path(r"C:\Mods\Missing.LUA"));
    }

    #[test]
    fn display_paths_remove_only_windows_verbatim_prefixes() {
        for (source, expected) in [
            (r"\\?\C:\mods\fix.lua", r"C:\mods\fix.lua"),
            (r"\\?\UNC\server\share\fix.lua", r"\\server\share\fix.lua"),
            (r"C:\mods\fix.lua", r"C:\mods\fix.lua"),
            ("/home/user/fix.lua", "/home/user/fix.lua"),
            (
                "https://example.com/fix.lua?download=1",
                "https://example.com/fix.lua?download=1",
            ),
        ] {
            assert_eq!(display_local_path(source), expected);
        }
    }

    #[test]
    fn remote_archives_are_not_local_paths() {
        assert!(!Drag::is_local_mod_path("https://example.com/mod.pak"));
        assert!(!Drag::is_local_mod_path(
            "https://example.com/fix.lua?download=1"
        ));
        assert!(!Drag::is_local_mod_path("https://mod.io/g/drg/m/example"));
        assert!(!Drag::is_local_mod_path(""));
    }
}

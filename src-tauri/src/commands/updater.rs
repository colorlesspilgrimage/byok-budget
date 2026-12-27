//! Rust-side Tauri Updater commands (no JS updater plugin permissions required).

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckInfo {
    pub current_version: String,
    pub available: bool,
    pub version: Option<String>,
    pub body: Option<String>,
    pub date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded: u64,
    pub content_length: Option<u64>,
}

pub fn check_info_from_parts(
    current_version: &str,
    found: Option<(String, Option<String>, Option<String>)>,
) -> UpdateCheckInfo {
    match found {
        Some((version, body, date)) => UpdateCheckInfo {
            current_version: current_version.to_string(),
            available: true,
            version: Some(version),
            body,
            date,
        },
        None => UpdateCheckInfo {
            current_version: current_version.to_string(),
            available: false,
            version: None,
            body: None,
            date: None,
        },
    }
}

/// Linux Tauri Updater only supports replacing AppImage bundles, not raw binaries
/// or `.deb` package installs. `APPIMAGE` env is set by the AppImage runtime.
pub fn install_support_error(os: &str, appimage_env_present: bool) -> Option<String> {
    if os == "linux" && !appimage_env_present {
        return Some(
            "In-app updates on Linux are supported for AppImage builds. If you installed the .deb package, download and install the newer .deb from the GitHub Releases page (verifying SHA256SUMS.txt)."
                .to_string(),
        );
    }
    None
}

pub fn debug_build_guard(is_debug_build: bool) -> Option<String> {
    if is_debug_build {
        return Some(
            "In-app updates are disabled in debug builds. Install a signed release bundle (or run pnpm tauri build --no-bundle / release build) to test the updater."
                .to_string(),
        );
    }
    None
}

#[tauri::command]
pub async fn updater_check(app: AppHandle) -> Result<UpdateCheckInfo, String> {
    if let Some(msg) = debug_build_guard(cfg!(debug_assertions)) {
        return Err(msg);
    }
    let current_version = app.package_info().version.to_string();
    let updater = app
        .updater()
        .map_err(|e| format!("Could not initialize updater: {e}"))?;
    match updater.check().await {
        Ok(Some(update)) => Ok(check_info_from_parts(
            &update.current_version,
            Some((
                update.version.clone(),
                update.body.clone(),
                update.date.map(|d| d.to_string()),
            )),
        )),
        Ok(None) => Ok(check_info_from_parts(&current_version, None)),
        Err(e) => Err(format!(
            "Update check failed (check your internet connection or try again later): {e}"
        )),
    }
}

#[tauri::command]
pub async fn updater_install_and_restart(app: AppHandle) -> Result<(), String> {
    if let Some(msg) = debug_build_guard(cfg!(debug_assertions)) {
        return Err(msg);
    }
    if let Some(msg) =
        install_support_error(std::env::consts::OS, std::env::var_os("APPIMAGE").is_some())
    {
        return Err(msg);
    }

    let updater = app
        .updater()
        .map_err(|e| format!("Could not initialize updater: {e}"))?;
    let update = updater
        .check()
        .await
        .map_err(|e| format!("Could not re-check latest update metadata: {e}"))?
        .ok_or_else(|| "No update is currently available to install.".to_string())?;

    let mut downloaded: u64 = 0;
    let progress_app = app.clone();
    update
        .download_and_install(
            move |chunk_len, total_len| {
                downloaded = downloaded.saturating_add(chunk_len as u64);
                let _ = progress_app.emit(
                    "updater-progress",
                    UpdateProgress {
                        downloaded,
                        content_length: total_len,
                    },
                );
            },
            || {},
        )
        .await
        .map_err(|e| {
            format!(
                "Could not download or verify update signature (nothing was replaced; existing install intact): {e}"
            )
        })?;

    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_info_mapping_handles_none_and_some() {
        let none = check_info_from_parts("1.0.0", None);
        assert!(!none.available);
        assert_eq!(none.current_version, "1.0.0");
        assert_eq!(none.version, None);

        let some = check_info_from_parts(
            "1.0.0",
            Some((
                "1.1.0".to_string(),
                Some("Bug fixes".to_string()),
                Some("2026-12-27".to_string()),
            )),
        );
        assert!(some.available);
        assert_eq!(some.version.as_deref(), Some("1.1.0"));
        assert_eq!(some.body.as_deref(), Some("Bug fixes"));

        // Verify camelCase serialization for frontend TS type.
        let json = serde_json::to_value(&some).unwrap();
        assert_eq!(json["currentVersion"], "1.0.0");
        assert!(json.get("current_version").is_none());

        let p = serde_json::to_value(UpdateProgress {
            downloaded: 512,
            content_length: Some(1024),
        })
        .unwrap();
        assert_eq!(p["contentLength"], 1024);
    }

    #[test]
    fn debug_build_guard_returns_friendly_message() {
        assert!(debug_build_guard(true).unwrap().contains("debug builds"));
        assert!(debug_build_guard(false).is_none());
    }

    #[test]
    fn linux_non_appimage_guard_explains_deb_manual_update() {
        assert!(install_support_error("linux", true).is_none());
        assert!(install_support_error("linux", false)
            .as_deref()
            .unwrap_or("")
            .contains(".deb"));
        assert!(install_support_error("macos", false).is_none());
        assert!(install_support_error("windows", false).is_none());
    }
}

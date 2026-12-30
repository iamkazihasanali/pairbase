//! New versions of the app. They come from the project's releases on GitHub,
//! and only one signed with our key is installed. The person says when.

use std::sync::{Mutex, atomic::Ordering};

use tauri::{AppHandle, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::Unsaved;

/// The new version that the last check found.
#[derive(Default)]
pub struct Found(Mutex<Option<Update>>);

/// The number of the new version, if there is one.
#[tauri::command]
pub async fn update_check(app: AppHandle, found: State<'_, Found>) -> Result<Option<String>, String> {
    // What `cargo build` makes isn't a release, so a release must not replace it.
    if tauri::is_dev() {
        return Ok(None);
    }
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let version = update.as_ref().map(|u| u.version.clone());
    *found.0.lock().unwrap() = update;
    Ok(version)
}

/// Installs what [`update_check`] found and starts the app again.
#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    found: State<'_, Found>,
    unsaved: State<'_, Unsaved>,
) -> Result<(), String> {
    let saved = || match unsaved.0.load(Ordering::Relaxed) {
        true => Err("Save or discard your edits first, because Pairbase has to restart".to_owned()),
        false => Ok(()),
    };
    let update = found.0.lock().unwrap().clone().ok_or("There is no update to install")?;
    let failed = |e| format!("The update didn't work: {e}");
    saved()?;
    let file = update.download(|_, _| {}, || {}).await.map_err(failed)?;
    // Someone may have started editing during the download.
    saved()?;
    update.install(file).map_err(failed)?;
    app.restart()
}

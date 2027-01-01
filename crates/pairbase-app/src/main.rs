//! The desktop window. It passes what the page asks for on to [`app::App`],
//! which uses `pairbase-core` for everything that touches a database.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
#[cfg(unix)]
mod relay;
mod sample;
#[cfg(unix)]
mod socket;
mod tools;
mod update;

use std::{
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use app::{App, Asked, Named, Problem, Vault, What};
use serde_json::Value;
use tauri::{
    AppHandle, Emitter, Manager, State, UserAttentionType, WindowEvent,
    menu::{Menu, MenuItem},
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

/// If the app can't start, the window opens anyway and says why.
type Started = Result<Arc<App>, String>;

fn started<'a>(app: &'a State<'_, Started>) -> Result<&'a Arc<App>, Problem> {
    app.as_ref().map_err(app::problem)
}

/// Whether the page has edits that aren't saved.
#[derive(Default)]
struct Unsaved(AtomicBool);

const NAME: &str = "app.pairbase.desktop";

/// Another folder to use, for trying things out without touching real data.
fn other_dir() -> Option<PathBuf> {
    std::env::var_os("PAIRBASE_DIR").filter(|_| cfg!(debug_assertions)).map(PathBuf::from)
}

/// Where the app keeps its files. `pairbase mcp` has to find the same place
/// without a window.
fn data_dir() -> Option<PathBuf> {
    let data = |home: PathBuf| match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        _ if cfg!(target_os = "macos") => home.join("Library/Application Support"),
        Some(dir) if dir.is_absolute() => dir,
        _ => home.join(".local/share"),
    };
    other_dir().or_else(|| Some(data(std::env::home_dir()?).join(NAME)))
}

/// The keychain of this computer.
struct Keychain;

impl Keychain {
    fn entry(id: &str) -> Result<keyring::Entry, String> {
        let name = if other_dir().is_some() { "app.pairbase.desktop.test" } else { NAME };
        keyring::Entry::new(name, id).map_err(|e| e.to_string())
    }
}

impl Vault for Keychain {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        match Self::entry(id)?.get_password() {
            Ok(text) => Ok(Some(text)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        Self::entry(id)?.set_password(secret).map_err(|e| e.to_string())
    }
    fn remove(&self, id: &str) -> Result<(), String> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[tauri::command]
async fn run(app: State<'_, Started>, request: Asked) -> Result<Value, Problem> {
    started(&app)?.run(request).await
}

/// The page says this whenever it changes, for [`leave`].
#[tauri::command]
fn unsaved(state: State<'_, Unsaved>, left: bool) {
    state.0.store(left, Ordering::Relaxed);
}

/// Quits, but asks first if edits would be lost.
fn leave(app: &AppHandle) {
    if !app.state::<Unsaved>().0.load(Ordering::Relaxed) {
        return app.exit(0);
    }
    let handle = app.clone();
    let mut question = app
        .dialog()
        .message("If you close Pairbase now, the values you changed but haven't saved are lost.")
        .title("Close without saving?")
        // The first button is the one Return presses, so it has to be the safe one.
        .buttons(MessageDialogButtons::OkCancelCustom("Keep editing".into(), "Close anyway".into()));
    // Without a window to belong to, it's a loose pop-up that is easy to miss.
    if let Some(window) = app.webview_windows().into_values().next() {
        let _ = window.unminimize().and_then(|()| window.show()).and_then(|()| window.set_focus());
        question = question.parent(&window);
    }
    question.show(move |stay| {
        if !stay {
            handle.exit(0);
        }
    });
}

/// The usual menu. On a Mac, its own Quit would end the app without asking.
fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    if cfg!(target_os = "macos")
        && let Some(first) = menu.items()?.first().and_then(|m| m.as_submenu())
    {
        first.remove_at(first.items()?.len() - 1)?;
        first.append(&MenuItem::with_id(app, "quit", "Quit Pairbase", true, Some("CmdOrCtrl+Q"))?)?;
    }
    Ok(menu)
}

/// Lets the person choose a file and returns its path. The file isn't read.
#[tauri::command]
async fn pick_file(window: tauri::Window, database: bool) -> Option<String> {
    let mut dialog = window.dialog().file().set_parent(&window);
    // Keys and certificates are mostly there. A database can be anywhere.
    if !database && let Some(home) = std::env::home_dir().map(|h| h.join(".ssh")).filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(home);
    }
    Some(dialog.blocking_pick_file()?.into_path().ok()?.display().to_string())
}

/// Saves rows to a file. Only the person can say where, in the save dialog.
#[tauri::command]
async fn export(
    window: tauri::Window,
    app: State<'_, Started>,
    id: String,
    what: What,
    csv: bool,
) -> Result<Option<Value>, Problem> {
    let kind = if csv { "csv" } else { "json" };
    let name = match &what {
        What::Look { look, .. } => look.table.replace(['/', '\\'], "-"),
        What::Sql(_) => "query".into(),
    };
    let dialog = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_file_name(format!("{name}.{kind}"))
        .add_filter(kind.to_uppercase(), &[kind]);
    let Some(path) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
    started(&app)?.export(&id, what, csv, &path).await.map(Some)
}

/// How a diagram can be saved.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Picture {
    Png,
    Svg,
}

/// Saves a diagram the page has drawn. Returns whether a place was chosen.
#[tauri::command]
async fn save_diagram(
    window: tauri::Window,
    name: String,
    kind: Picture,
    bytes: Vec<u8>,
) -> Result<bool, Problem> {
    let kind = match kind {
        Picture::Png => "png",
        Picture::Svg => "svg",
    };
    let name = name.replace(['/', '\\'], "-");
    let dialog = window.dialog().file().set_parent(&window);
    let dialog =
        dialog.set_file_name(format!("{name} diagram.{kind}")).add_filter(kind.to_uppercase(), &[kind]);
    let Some(path) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) else { return Ok(false) };
    app::private(&path)?.write_all(&bytes)?;
    Ok(true)
}

/// Lets the person choose a file and shows what adding its rows would do.
#[tauri::command]
async fn import(
    window: tauri::Window,
    app: State<'_, Started>,
    id: String,
    table: Named,
) -> Result<Option<Value>, Problem> {
    let kinds = ["csv", "tsv", "txt", "json", "ndjson", "jsonl"];
    let dialog = window.dialog().file().set_parent(&window).add_filter("CSV or JSON", &kinds);
    let Some(path) = dialog.blocking_pick_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
    started(&app)?.import(id, table, &path).await.map(Some)
}

/// Writes a table or a whole database to a file as SQL. `job` can stop it.
#[tauri::command]
async fn dump(
    window: tauri::Window,
    app: State<'_, Started>,
    id: String,
    table: Option<Named>,
    name: String,
    job: u64,
) -> Result<Option<Value>, Problem> {
    let name = name.replace(['/', '\\'], "-");
    let dialog = window.dialog().file().set_parent(&window);
    let dialog = dialog.set_file_name(format!("{name}.sql")).add_filter("SQL", &["sql"]);
    let Some(path) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
    started(&app)?.dump(&id, table, job, &path).await.map(Some)
}

/// Tells the page that something about AI tools changed. If the person has to
/// decide, the window comes to the front.
fn ring(app: &AppHandle, person: bool, saved: Option<serde_json::Value>) {
    let _ = app.emit("ai", serde_json::json!({ "person": person, "saved": saved }));
    if person && let Some(window) = app.webview_windows().into_values().next() {
        let _ = window.unminimize().and_then(|()| window.show()).and_then(|()| window.set_focus());
        let _ = window.request_user_attention(Some(UserAttentionType::Critical));
    }
}

fn storage_dir(window: &AppHandle) -> Result<PathBuf, String> {
    Ok(match (cfg!(unix), data_dir()) {
        (true, Some(dir)) => dir,
        _ => window.path().app_data_dir().map_err(|e| e.to_string())?,
    })
}

#[tauri::command]
async fn sample_database(app: AppHandle) -> Result<String, String> {
    let dir = storage_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || sample::create(&dir)).await.map_err(|e| e.to_string())?
}

fn start(window: &AppHandle) -> Started {
    let dir = storage_dir(window)?;
    let app = App::new(dir.clone(), Keychain).map_err(|e| e.message)?;
    let handle = window.clone();
    app.on_ai(move |person, saved| ring(&handle, person, saved));
    #[cfg(unix)]
    tauri::async_runtime::spawn(socket::serve(app.clone(), dir));
    #[cfg(not(unix))]
    app.ai_trouble("AI access doesn't work on this system yet.".into());
    Ok(app)
}

fn main() {
    // This is how AI tools start it. There is no window then.
    #[cfg(unix)]
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        let Some(dir) = data_dir() else {
            eprintln!("Pairbase: there is no home folder");
            std::process::exit(1);
        };
        std::process::exit(relay::run(dir, std::env::args().nth(2).as_deref()));
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Unsaved::default())
        .manage(update::Found::default())
        .menu(menu)
        .on_menu_event(|app, event| {
            if event.id() == "quit" {
                leave(app);
            }
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<Unsaved>().0.load(Ordering::Relaxed)
            {
                api.prevent_close();
                leave(window.app_handle());
            }
        })
        .setup(|window| {
            window.manage(start(window.handle()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            run,
            pick_file,
            sample_database,
            export,
            save_diagram,
            import,
            dump,
            unsaved,
            update::update_check,
            update::update_install
        ])
        .run(tauri::generate_context!())
        .expect("Pairbase could not start");
}

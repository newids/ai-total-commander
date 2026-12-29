//! Tauri glue. All logic lives in `cmdr-core`; commands here only move work off the
//! UI thread and translate errors to strings.
use std::sync::Arc;

use cmdr_core::{
    BatchResult, BatchSummary, Engine, Listing, Plan, PlanReport, Progress, Root, TextPreview,
};
use tauri::{Manager, State, ipc::Channel};

struct AppState {
    engine: Arc<Engine>,
}

type CmdResult<T> = Result<T, String>;

async fn blocking<T, F>(f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> CmdResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn home_dir() -> String {
    // Measurement only: lets the GPUI bake-off open both apps on the same folder.
    if let Ok(dir) = std::env::var("CMDR_BENCH_START_DIR") {
        if std::path::Path::new(&dir).is_dir() {
            return dir;
        }
    }
    cmdr_core::home_dir()
}

#[tauri::command]
fn roots() -> Vec<Root> {
    cmdr_core::roots()
}

#[tauri::command]
async fn list_dir(path: String) -> CmdResult<Listing> {
    blocking(move || cmdr_core::list_dir(&path).map_err(|e| e.to_string())).await
}

#[tauri::command]
async fn read_text_preview(path: String, max_bytes: usize) -> CmdResult<TextPreview> {
    blocking(move || cmdr_core::read_text_preview(&path, max_bytes).map_err(|e| e.to_string()))
        .await
}

#[tauri::command]
async fn validate_plan(state: State<'_, AppState>, plan: Plan) -> CmdResult<PlanReport> {
    let engine = state.engine.clone();
    blocking(move || Ok(engine.validate(&plan))).await
}

#[tauri::command]
async fn execute_plan(
    state: State<'_, AppState>,
    plan: Plan,
    on_progress: Channel<Progress>,
) -> CmdResult<BatchResult> {
    let engine = state.engine.clone();
    blocking(move || {
        engine
            .execute(&plan, &mut |p| {
                let _ = on_progress.send(p);
            })
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn history(state: State<'_, AppState>, limit: usize) -> CmdResult<Vec<BatchSummary>> {
    let engine = state.engine.clone();
    blocking(move || engine.history(limit).map_err(|e| e.to_string())).await
}

#[tauri::command]
async fn undo(
    state: State<'_, AppState>,
    batch_id: String,
    on_progress: Channel<Progress>,
) -> CmdResult<BatchResult> {
    let engine = state.engine.clone();
    blocking(move || {
        engine
            .undo(&batch_id, &mut |p| {
                let _ = on_progress.send(p);
            })
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
fn open_path(path: String) -> CmdResult<()> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let engine = Engine::open(&data_dir)?;
            app.manage(AppState {
                engine: Arc::new(engine),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            home_dir,
            roots,
            list_dir,
            read_text_preview,
            validate_plan,
            execute_plan,
            history,
            undo,
            open_path
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

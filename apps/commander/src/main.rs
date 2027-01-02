//! Commander AI: a two-pane file manager. See ARCHITECTURE.md.
#![windows_subsystem = "windows"]

mod app;
mod commands;
mod dialogs;
mod features;
mod flow;
mod format;
mod i18n;
mod icons;
mod keymap;
mod matching;
mod paths;
mod plan;
mod sort;
mod state;
mod theme;
mod ui;
mod views;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

use app::Commander;
use state::saved::{Saved, data_dir};

/// The optional argument is the folder to start in.
fn main() {
    // The app starts itself like this to read documents; see `state/reader.rs`.
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(arg) if arg == state::reader::ARGUMENT => std::process::exit(state::reader::serve(args.next())),
        // Agents start it like this; see `features/agents.rs`.
        Some(arg) if arg == features::agents::ARGUMENT => std::process::exit(features::agents::serve()),
        _ => {}
    }
    let start = std::env::args_os().nth(1).and_then(|dir| {
        let dir = std::path::absolute(dir).ok()?;
        Some(dir.to_string_lossy().into_owned())
    });
    application().with_assets(icons::Icons).run(move |cx: &mut App| {
        let data_dir = data_dir();
        let saved = Saved::load(&data_dir);
        let (width, height) = saved.window.unwrap_or((1280., 800.));
        let bounds = Bounds::centered(None, size(px(width.max(640.)), px(height.max(400.))), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(640.), px(400.))),
                titlebar: Some(TitlebarOptions { title: Some(i18n::t("app.title").into()), ..Default::default() }),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Commander::new(data_dir, saved, start, window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

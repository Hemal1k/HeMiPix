// HeMiPix – converts photos (HEIC from iPhones, JPG, PNG, WebP, TIFF …) to JPG, PNG, WebP or TIFF in batches; smaller and cropped if wanted.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod container;
mod convert;
mod crop;
mod deps;
mod i18n;
mod inbox;
mod info;
mod launcher;
mod log;
mod look;
mod settings;
mod shell_menu;
mod sys;
mod theme;
mod ui;

use gpui_kit::*;
use std::path::PathBuf;

fn main() {
    // the installer after an installation or a move to another folder: the File Explorer item points to this exe
    if std::env::args().nth(1).as_deref() == Some("--repair") {
        shell_menu::repair();
        return;
    }
    // photos / folders given on the command line (also the way the File Explorer item starts it)
    let paths: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .collect();

    // HeMiPix runs already: it gets the photos, this one ends
    if !inbox::first() {
        inbox::send(&paths);
        return;
    }
    // what the first window left unread last time is old
    let _ = inbox::take();
    shell_menu::repair_if_broken();

    // the icons the components draw (the spinner); without them they stay blank
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            use gpui_kit::component::theme::{Theme, ThemeRegistry};
            // the colors of the components (tooltips, scroll bars): HeMi Light / HeMi Dark, the window itself over Mica
            if ThemeRegistry::global_mut(cx)
                .load_themes_from_str(include_str!("../assets/hemi-theme.json"))
                .is_ok()
            {
                let themes = ThemeRegistry::global(cx).themes();
                if let (Some(light), Some(dark)) =
                    (themes.get("HeMi Light"), themes.get("HeMi Dark"))
                {
                    let (light, dark) = (light.clone(), dark.clone());
                    Theme::update(cx, |t| {
                        t.light_theme = light;
                        t.dark_theme = dark;
                    });
                }
            }
            let options = WindowOptions {
                // Mica on Windows 11 22H2 and newer; older Windows: the plain color of the window (app.rs)
                window_background: if theme::mica() {
                    WindowBackgroundAppearance::MicaBackdrop
                } else {
                    WindowBackgroundAppearance::Opaque
                },
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(980.0), px(660.0)),
                    cx,
                ))),
                window_min_size: Some(size(px(760.0), px(520.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("HeMiPix".into()),
                    ..Default::default()
                }),
                app_id: Some("HeMiPix".into()),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| app::HeMiPixApp::new(paths, window, cx))
            })
            .detach();
        });
}

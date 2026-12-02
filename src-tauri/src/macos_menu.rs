use objc2_foundation::NSLocale;
use serde::Deserialize;

pub fn language() -> &'static str {
    NSLocale::preferredLanguages()
        .to_vec()
        .iter()
        .find_map(|tag| match tag.to_string().split(['-', '_']).next()? {
            "cs" => Some("cs"),
            "en" => Some("en"),
            "ru" => Some("ru"),
            "sk" => Some("sk"),
            _ => None,
        })
        .unwrap_or("en")
}

#[derive(Deserialize)]
struct Catalog {
    menu: MenuLabels,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MenuLabels {
    about: String,
    services: String,
    hide: String,
    hide_others: String,
    quit: String,
    file: String,
    new_tab: String,
    new_window: String,
    open: String,
    close_tab: String,
    close_window: String,
    edit: String,
    undo: String,
    redo: String,
    cut: String,
    copy: String,
    paste: String,
    select_all: String,
    find: String,
    window: String,
    minimize: String,
    maximize: String,
    fullscreen: String,
}

fn labels(language: &str) -> tauri::Result<MenuLabels> {
    let catalog = match language {
        "cs" => include_str!("../../src/locales/cs.json"),
        "ru" => include_str!("../../src/locales/ru.json"),
        "sk" => include_str!("../../src/locales/sk.json"),
        _ => include_str!("../../src/locales/en.json"),
    };
    Ok(serde_json::from_str::<Catalog>(catalog)?.menu)
}

pub fn build(
    app: &tauri::AppHandle,
    language: &str,
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{
        AboutMetadata, Menu, MenuItem, PredefinedMenuItem as Native, Submenu, WINDOW_SUBMENU_ID,
    };
    let labels = labels(language)?;
    let about = AboutMetadata {
        icon: Some(tauri::include_image!("icons/128x128.png")),
        ..Default::default()
    };
    Menu::with_items(
        app,
        &[
            &Submenu::with_items(
                app,
                "Preview Pro Max",
                true,
                &[
                    &Native::about(app, Some(&labels.about), Some(about))?,
                    &Native::separator(app)?,
                    &Native::services(app, Some(&labels.services))?,
                    &Native::separator(app)?,
                    &Native::hide(app, Some(&labels.hide))?,
                    &Native::hide_others(app, Some(&labels.hide_others))?,
                    &Native::separator(app)?,
                    &MenuItem::with_id(app, "quit", &labels.quit, true, Some("CmdOrCtrl+Q"))?,
                ],
            )?,
            &Submenu::with_items(
                app,
                &labels.file,
                true,
                &[
                    &MenuItem::with_id(app, "new-tab", &labels.new_tab, true, Some("CmdOrCtrl+T"))?,
                    &MenuItem::with_id(
                        app,
                        "new-window",
                        &labels.new_window,
                        true,
                        Some("CmdOrCtrl+N"),
                    )?,
                    &MenuItem::with_id(app, "open", &labels.open, true, Some("CmdOrCtrl+O"))?,
                    &Native::separator(app)?,
                    &MenuItem::with_id(
                        app,
                        "close-tab",
                        &labels.close_tab,
                        true,
                        Some("CmdOrCtrl+W"),
                    )?,
                    &MenuItem::with_id(
                        app,
                        "close-window",
                        &labels.close_window,
                        true,
                        Some("CmdOrCtrl+Shift+W"),
                    )?,
                ],
            )?,
            &Submenu::with_items(
                app,
                &labels.edit,
                true,
                &[
                    &MenuItem::with_id(app, "undo", &labels.undo, true, Some("CmdOrCtrl+Z"))?,
                    &MenuItem::with_id(app, "redo", &labels.redo, true, Some("CmdOrCtrl+Shift+Z"))?,
                    &Native::separator(app)?,
                    &Native::cut(app, Some(&labels.cut))?,
                    &Native::copy(app, Some(&labels.copy))?,
                    &Native::paste(app, Some(&labels.paste))?,
                    &Native::select_all(app, Some(&labels.select_all))?,
                    &Native::separator(app)?,
                    &MenuItem::with_id(app, "find", &labels.find, true, Some("CmdOrCtrl+F"))?,
                ],
            )?,
            &Submenu::with_id_and_items(
                app,
                WINDOW_SUBMENU_ID,
                &labels.window,
                true,
                &[
                    &Native::minimize(app, Some(&labels.minimize))?,
                    &Native::maximize(app, Some(&labels.maximize))?,
                    &Native::fullscreen(app, Some(&labels.fullscreen))?,
                ],
            )?,
        ],
    )
}

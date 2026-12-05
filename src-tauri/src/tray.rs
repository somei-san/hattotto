use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, State,
};

use crate::i18n::{self, Lang, Msg};
use crate::model::{AppState, RecoverMutex};
use crate::window::{
    arrange_notes, create_note_with_window, open_settings_window, open_trash_window, reopen_notes,
};

// ── System Tray ─────────────────────────────────────────────

/// トレイアイコンの固定 ID。言語変更時に `app.tray_by_id` で取り直して更新するために使う。
const TRAY_ID: &str = "main-tray";

/// 起動時に一度だけ呼ぶ。トレイアイコンを作成してイベントハンドラを登録する。
/// 言語切り替えでの組み直しは `rebuild_tray` を使う（同じ ID でアイコンが二重に生えないようにするため）。
pub(crate) fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let (lang, show_tray_icon) = {
        let state = app.state::<AppState>();
        let settings = state.settings.recover();
        (i18n::resolve(settings.language), settings.show_tray_icon)
    };
    let menu = build_menu(app, lang)?;

    let icon = tauri::include_image!("icons/tray.png");

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .icon_as_template(true)
        .menu(&menu)
        .tooltip(i18n::app_name(lang))
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray_new_note" => {
                let state: State<AppState> = app.state();
                create_note_with_window(app, &state, None);
            }
            "tray_bring_all_to_front" => {
                // Dock アイコンのクリックと同じ動き。⌘W で閉じた付箋も開き直す
                reopen_notes(app);
            }
            "tray_arrange_notes" => {
                arrange_notes(app, None);
            }
            "tray_trash" => {
                open_trash_window(app);
            }
            "tray_settings" => {
                open_settings_window(app, Some("settings"));
            }
            "tray_help" => {
                open_settings_window(app, Some("help"));
            }
            "tray_quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .build(app)?;

    if !show_tray_icon {
        set_tray_visible(app, false)?;
    }

    Ok(())
}

/// トレイアイコンの表示/非表示を切り替える。`TrayIconBuilder` に visible オプションが無いため
/// build 後にこの関数で反映する。トレイが無ければ何もしない（`rebuild_tray` と同じパターン）。
pub(crate) fn set_tray_visible(app: &AppHandle, visible: bool) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return Ok(());
    };
    tray.set_visible(visible)
}

/// 現在の設定言語でトレイのメニューとツールチップを組み直す。
pub(crate) fn rebuild_tray(app: &AppHandle) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return Ok(());
    };
    let lang = i18n::resolve(app.state::<AppState>().settings.recover().language);
    let menu = build_menu(app, lang)?;
    tray.set_menu(Some(menu))?;
    tray.set_tooltip(Some(i18n::app_name(lang)))?;
    Ok(())
}

fn build_menu(app: &AppHandle, lang: Lang) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, msg: Msg, accel: Option<&str>| {
        MenuItem::with_id(app, id, i18n::text(lang, msg), true, accel)
    };
    let new_note = item("tray_new_note", Msg::NewNote, Some("CmdOrCtrl+N"))?;
    let bring_all = item("tray_bring_all_to_front", Msg::TrayBringAllToFront, None)?;
    let arrange = item("tray_arrange_notes", Msg::ArrangeNotes, None)?;
    let trash = item("tray_trash", Msg::MenuTrash, Some("CmdOrCtrl+Shift+T"))?;
    let settings = item("tray_settings", Msg::MenuSettings, Some("CmdOrCtrl+,"))?;
    let help = item("tray_help", Msg::MenuHelp, None)?;
    let quit = item("tray_quit", Msg::TrayQuit, Some("CmdOrCtrl+Q"))?;
    Menu::with_items(
        app,
        &[
            &new_note,
            &bring_all,
            &arrange,
            &PredefinedMenuItem::separator(app)?,
            &trash,
            &PredefinedMenuItem::separator(app)?,
            &settings,
            &help,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )
}

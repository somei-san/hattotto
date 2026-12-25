mod autostart;
mod cli;
mod commands;
mod context_menu;
mod i18n;
mod image_actions;
mod inbox;
mod macos_prefs;
mod menu;
pub mod model;
mod note_edit;
mod persistence;
mod tray;
mod window;

use std::sync::Mutex;
use std::time::Instant;

use tauri::{Manager, State};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_log::{RotationStrategy, Target, TargetKind};

use i18n::{Lang, Msg};
use model::{next_color_key, resolve_color, AppState, Note, RecoverMutex, Settings};
use persistence::{
    load_notes, load_settings, load_trash, save_notes, should_create_welcome_notes, Loaded,
};
use window::{create_note_with_window, open_note_window, reopen_notes};

// ── App Entry ───────────────────────────────────────────────

pub fn run() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }

    macos_prefs::disable_press_and_hold();

    let data_dir = persistence::data_dir();
    // `notes_source_ok` / `trash_source_ok` は「実ファイルから読めた（Loaded::Ok）」かどうか。
    // `notes_loaded` 等（Missing も true）と合わせて、スイープの可否判定
    // （`persistence::should_sweep_images`）に渡す
    let (notes, notes_loaded, notes_load_error, notes_source_ok) = match load_notes(&data_dir) {
        Loaded::Missing => (Vec::new(), true, None, false),
        Loaded::Ok(v) => (v, true, None, true),
        Loaded::Unreadable(e) => (Vec::new(), false, Some(e), false),
    };
    let (settings, settings_loaded, settings_load_error) = match load_settings(&data_dir) {
        Loaded::Missing => (Settings::default(), true, None),
        Loaded::Ok(v) => (v, true, None),
        Loaded::Unreadable(e) => (Settings::default(), false, Some(e)),
    };
    let (trash, trash_loaded, trash_load_error, trash_source_ok) = match load_trash(&data_dir) {
        Loaded::Missing => (Vec::new(), true, None, false),
        Loaded::Ok(v) => (v, true, None, true),
        Loaded::Unreadable(e) => (Vec::new(), false, Some(e), false),
    };
    let state = AppState {
        notes: Mutex::new(notes),
        settings: Mutex::new(settings),
        trash: Mutex::new(trash),
        last_bring_to_front: Mutex::new(Instant::now() - std::time::Duration::from_secs(10)),
        last_focused_note: Mutex::new(None),
        context_menu_note_id: Mutex::new(String::new()),
        context_menu_image_path: Mutex::new(None),
        data_dir,
        notes_loaded,
        settings_loaded,
        trash_loaded,
        notes_load_error,
        settings_load_error,
        trash_load_error,
    };

    tauri::Builder::default()
        // 2 個目のインスタンスは同じ notes.json を別々に書き戻して互いの変更を消すため、
        // 起動そのものを止める。データディレクトリに触る前に終了させる必要があるので、
        // このプラグインは他より先に登録する
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if argv.iter().any(|arg| arg == inbox::PROCESS_INBOX_ARG) {
                // ここはメインスレッドではない。付箋の一覧はメインスレッドだけが書き換える
                let handle = app.clone();
                if let Err(e) = app.run_on_main_thread(move || inbox::process(&handle)) {
                    log::error!("Failed to process inbox: {e}");
                }
                return;
            }
            reopen_notes(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![autostart::AUTOSTART_ARG]),
        ))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        // ログは補助機能なので、初期化に失敗しても起動は止めない。
        // `tauri_plugin_log::Builder::build()` は内部で失敗を setup の Err として
        // 伝播させ、`app.build().expect(...)` の panic につながる。`split()` +
        // `attach_logger()` を自前の plugin setup 内で呼び、エラーは握り潰して
        // 常に `Ok(())` を返すことでこの経路を避ける
        .plugin(
            tauri::plugin::Builder::<_, ()>::new("hattotto-log")
                .setup(|app_handle, _api| {
                    let split = tauri_plugin_log::Builder::new()
                        .targets([
                            Target::new(TargetKind::LogDir { file_name: None }),
                            Target::new(TargetKind::Stdout),
                        ])
                        .max_file_size(1_000_000)
                        .rotation_strategy(RotationStrategy::KeepOne)
                        // 依存クレート（tauri / wry / tao 等）の Info ログで
                        // 1MB のローテーション上限を食い切ると、追跡したい
                        // 自アプリの error まで KeepOne で失われる。全体は Warn
                        // に絞り、自クレートだけ Info まで通す
                        .level(log::LevelFilter::Warn)
                        .level_for(env!("CARGO_PKG_NAME"), log::LevelFilter::Info)
                        .split(app_handle);
                    match split {
                        Ok((_plugin, max_level, logger)) => {
                            if let Err(e) = tauri_plugin_log::attach_logger(max_level, logger) {
                                eprintln!("Failed to attach logger: {e}");
                            }
                        }
                        Err(e) => eprintln!("Failed to initialize logger: {e}"),
                    }
                    Ok(())
                })
                .build(),
        )
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::get_note,
            commands::update_note_content,
            commands::update_note_color,
            commands::update_note_geometry,
            commands::update_note_zoom,
            commands::update_note_pinned,
            commands::delete_note,
            commands::create_note,
            commands::arrange_notes,
            commands::get_settings,
            commands::update_settings,
            commands::open_settings,
            commands::preview_note,
            commands::get_trash,
            commands::get_trash_max,
            commands::restore_note,
            commands::empty_trash,
            commands::open_trash,
            commands::show_context_menu,
            commands::save_pasted_image,
            commands::open_image,
            commands::delete_image,
            commands::copy_image,
            commands::cut_image,
            commands::copy_markdown,
        ])
        .setup(move |app| {
            // Set up app menu and system tray
            if let Err(e) = menu::setup_app_menu(app.handle()) {
                log::error!("Failed to setup app menu: {e}");
            }
            if let Err(e) = tray::setup_tray(app.handle()) {
                log::error!("Failed to setup tray: {e}");
            }

            let state: State<AppState> = app.state();

            // データファイルが読めなかった場合、付箋ウィンドウを開かずに伝えて終了する。
            // このまま起動を続けても保存は拒否されるので、ユーザーがファイルを片付けて
            // 起動し直せる状態に戻すのが唯一の道筋になる。
            let unreadable = [
                ("notes.json", state.notes_loaded),
                ("settings.json", state.settings_loaded),
                ("trash.json", state.trash_loaded),
            ]
            .iter()
            .filter(|(_, loaded)| !loaded)
            .map(|(name, _)| *name)
            .collect::<Vec<_>>();

            // 原因をログに残す。ファイルの中身（付箋本文等）は含めず、
            // io / serde エラーの文字列だけを出す
            for (name, err) in [
                ("notes.json", &state.notes_load_error),
                ("settings.json", &state.settings_load_error),
                ("trash.json", &state.trash_load_error),
            ] {
                if let Some(e) = err {
                    log::error!("data file unreadable: {name} ({e})");
                }
            }

            if !unreadable.is_empty() {
                let lang = i18n::resolve(state.settings.recover().language);
                let separator = match lang {
                    Lang::Ja => "、",
                    Lang::En => ", ",
                };
                let open_folder = app
                    .dialog()
                    .message(
                        i18n::text(lang, Msg::DataLoadFailed)
                            .replace("{files}", &unreadable.join(separator)),
                    )
                    .title(i18n::app_name(lang))
                    .buttons(MessageDialogButtons::OkCancelCustom(
                        i18n::text(lang, Msg::DataLoadFailedOpenFolder).to_string(),
                        i18n::text(lang, Msg::DataLoadFailedCancel).to_string(),
                    ))
                    .blocking_show();

                if open_folder {
                    // データフォルダ名が .app で終わるため、Finder はこれをアプリケーション
                    // バンドルとみなし、フォルダとして開けない。-R でファイルを選択状態に
                    // すれば起動を試みずに済む。直後にプロセスを落とすので完了を待つ
                    let result = std::process::Command::new("open")
                        .arg("-R")
                        .args(unreadable.iter().map(|name| state.data_dir.join(name)))
                        .status();
                    match result {
                        Ok(status) if !status.success() => {
                            log::error!("Failed to reveal data files: open exited with {status}");
                        }
                        Err(e) => log::error!("Failed to reveal data files: {e}"),
                        Ok(_) => {}
                    }
                }
                // Tauri の終了処理を通さずに落とす。この状態では何も書き込ませたくない
                std::process::exit(0);
            }

            autostart::migrate_launch_agent(app.handle());

            // single-instance プラグインは他のプラグインより先に登録してあり、2 個目の
            // インスタンスはここへ来る前に exit している。全プラグイン登録後のこの
            // setup 内でスイープすることで、1 個目のインスタンスの undo 履歴にしか
            // 参照が無い画像や、ペースト直後でデバウンス保存前の画像を
            // 2 個目のインスタンスが誤って消す事故を避ける
            if persistence::should_sweep_images(
                state.notes_loaded,
                state.trash_loaded,
                notes_source_ok,
                trash_source_ok,
            ) {
                let notes_guard = state.notes.recover();
                let trash_guard = state.trash.recover();
                persistence::sweep_orphaned_images(&state.data_dir, &notes_guard, &trash_guard);
            }

            // Restore saved notes
            let notes = state.notes.recover().clone();

            if should_create_welcome_notes(state.notes_loaded, notes_source_ok) {
                // notes.json が存在しない初回起動だけサンプル付箋を作る。付箋を全削除した
                // 後の再起動（notes.json は残り 0 件）では作り直さない。
                // 日本語版と英語版の 2 枚を作るのは、OS ロケールに関わらず両方見せるため
                drop(notes);
                let (default_color, default_zoom) = {
                    let settings = state.settings.recover();
                    (settings.default_color.clone(), settings.default_zoom)
                };
                let color_ja = resolve_color(&default_color);
                let color_en = next_color_key(&color_ja);

                let mut note_ja = Note::new(&color_ja);
                note_ja.content = String::from(i18n::welcome_note(Lang::Ja));
                note_ja.zoom = default_zoom;

                let mut note_en = Note::new(color_en);
                note_en.content = String::from(i18n::welcome_note(Lang::En));
                note_en.zoom = default_zoom;
                note_en.x += note_en.width + 20.0;

                open_note_window(app.handle(), &note_ja);
                open_note_window(app.handle(), &note_en);
                let mut notes = state.notes.recover();
                notes.push(note_ja);
                notes.push(note_en);
                if let Err(e) = save_notes(&state, &notes) {
                    log::error!("save notes error: {}", e);
                }
            } else if notes.is_empty()
                && !autostart::launched_from_autostart(std::env::args())
                && inbox::pending(&state.data_dir).is_empty()
            {
                // 付箋 0 件のまま起動すると、ウィンドウが 1 枚も無く操作の入口が
                // メニューバーとアプリメニューしか残らない。トレイアイコンは設定で
                // 消せるので、1 枚作って必ず入口を用意する。
                // ただし自動起動での起動は、バックグラウンドで常駐させたいだけの
                // 使い方と噛み合わないため、意図しない空付箋を作らない
                create_note_with_window(app.handle(), &state, None);
            } else {
                for note in &notes {
                    open_note_window(app.handle(), note);
                }
            }

            // CLI の依頼で起動したときと、前回の終了間際に置かれた依頼が残っているとき
            inbox::process(app.handle());

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Hattotto")
        .run(|app, event| match event {
            tauri::RunEvent::Reopen { .. } => reopen_notes(app),
            // 最後の付箋を削除するとウィンドウが 1 枚も無くなり、既定ではそこでアプリ本体が
            // 終了する。メニューバーのアイコンとアプリメニューも道連れになるので、
            // ウィンドウ都合の終了だけ止めて常駐させる。
            // `code` が `Some` なのは `app.exit()` を通ったとき、つまりトレイの「終了」で、
            // そちらはそのまま終了させる。アプリメニューの Quit と OS のログアウト・
            // シャットダウンは `NSApp terminate:` でここを通らずに落ちるので影響しない
            tauri::RunEvent::ExitRequested { api, code, .. } if code.is_none() => {
                api.prevent_exit();
            }
            _ => {}
        });
}

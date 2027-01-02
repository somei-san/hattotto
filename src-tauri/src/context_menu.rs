use tauri::image::Image;
use tauri::menu::{
    CheckMenuItem, ContextMenu, IconMenuItem, Menu, MenuItem, NativeIcon, PredefinedMenuItem,
    Submenu,
};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{confirm_delete_if_needed, do_delete_note};
use crate::i18n::{self, Lang, Msg};
use crate::image_actions;
use crate::model::{is_valid_color_key, AppState, RecoverMutex, COLOR_DEFS};
use crate::persistence::save_notes;
use crate::window::{
    arrange_notes, create_note_with_window, open_settings_window, open_trash_window,
};

/// Entries of the "Format" submenu: the name note.js uses (`toggleFormat`) and its label.
const FORMATS: &[(&str, Msg)] = &[
    ("heading", Msg::FormatHeading),
    ("bold", Msg::FormatBold),
    ("italic", Msg::FormatItalic),
    ("strike", Msg::FormatStrike),
    ("bullet", Msg::FormatBullet),
    ("check", Msg::FormatCheck),
    ("ordered", Msg::FormatOrdered),
    ("quote", Msg::FormatQuote),
    ("code", Msg::FormatCode),
];

/// What the "Format" submenu shows for the text that was right-clicked.
#[derive(serde::Deserialize)]
pub(crate) struct FormatState {
    /// Whether formatting applies there (not in a code block, on an image, or outside the text).
    enabled: bool,
    /// Formats already applied, shown with a check mark.
    active: Vec<String>,
}

/// Generate a colored circle icon (16×16 RGBA) for context menu color items.
fn color_circle(r: u8, g: u8, b: u8) -> Image<'static> {
    const S: u32 = 16;
    let mut rgba = vec![0u8; (S * S * 4) as usize];
    let c = S as f32 / 2.0;
    let rad = c - 1.0;
    for y in 0..S {
        for x in 0..S {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let i = ((y * S + x) * 4) as usize;
            if d <= rad {
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 255;
            }
        }
    }
    Image::new_owned(rgba, S, S)
}

/// Build and display the note context menu. Returns Err on menu construction failure.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_context_menu(
    app: &AppHandle,
    webview_win: &tauri::WebviewWindow,
    is_pinned: bool,
    current_color: &str,
    image_path: Option<&str>,
    has_selection: bool,
    format: &FormatState,
    lang: Lang,
) -> tauri::Result<()> {
    let color_items: Vec<IconMenuItem<tauri::Wry>> = COLOR_DEFS
        .iter()
        .map(|c| {
            let check = if c.key == current_color {
                "✓ "
            } else {
                "    "
            };
            IconMenuItem::with_id(
                app,
                format!("ctx_color_{}", c.key),
                format!("{}{}", check, i18n::color_label(lang, c.key)),
                true,
                Some(color_circle(c.r, c.g, c.b)),
                None::<&str>,
            )
        })
        .collect::<tauri::Result<Vec<_>>>()?;

    let copy = PredefinedMenuItem::copy(app, None)?;
    let paste = PredefinedMenuItem::paste(app, None)?;
    // 選択範囲があるときだけ「Markdown をコピー」を足す（通常の Copy の直後）
    let copy_markdown = has_selection
        .then(|| {
            MenuItem::with_id(
                app,
                "ctx_copy_markdown",
                i18n::text(lang, Msg::CtxCopyMarkdown),
                true,
                None::<&str>,
            )
        })
        .transpose()?;
    // 画像上で開いたときだけ「画像を開く」「Finder で表示」「画像をコピー」を足す
    let image_items = image_path
        .map(|_| {
            Ok::<_, tauri::Error>((
                PredefinedMenuItem::separator(app)?,
                MenuItem::with_id(
                    app,
                    "ctx_open_image",
                    i18n::text(lang, Msg::CtxOpenImage),
                    true,
                    None::<&str>,
                )?,
                MenuItem::with_id(
                    app,
                    "ctx_reveal_image",
                    i18n::text(lang, Msg::CtxRevealImage),
                    true,
                    None::<&str>,
                )?,
                MenuItem::with_id(
                    app,
                    "ctx_copy_image",
                    i18n::text(lang, Msg::CtxCopyImage),
                    true,
                    None::<&str>,
                )?,
            ))
        })
        .transpose()?;
    let format_items = FORMATS
        .iter()
        .map(|(name, label)| {
            CheckMenuItem::with_id(
                app,
                format!("ctx_format_{name}"),
                i18n::text(lang, *label),
                format.enabled,
                format.active.iter().any(|f| f == name),
                None::<&str>,
            )
        })
        .collect::<tauri::Result<Vec<_>>>()?;
    let format_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
        format_items.iter().map(|item| item as _).collect();
    let format_menu = Submenu::with_items(
        app,
        i18n::text(lang, Msg::CtxFormat),
        format.enabled,
        &format_refs,
    )?;
    let sep_format = PredefinedMenuItem::separator(app)?;
    let sep0 = PredefinedMenuItem::separator(app)?;
    let pin_label = if is_pinned {
        Msg::CtxUnpin
    } else {
        Msg::CtxPin
    };
    let pin = MenuItem::with_id(
        app,
        "ctx_pin",
        i18n::text(lang, pin_label),
        true,
        None::<&str>,
    )?;
    let new_note = IconMenuItem::with_id_and_native_icon(
        app,
        "ctx_new",
        i18n::text(lang, Msg::NewNote),
        true,
        Some(NativeIcon::Add),
        Some("CmdOrCtrl+N"),
    )?;
    let arrange = MenuItem::with_id(
        app,
        "ctx_arrange_notes",
        i18n::text(lang, Msg::ArrangeNotes),
        true,
        None::<&str>,
    )?;
    let delete = IconMenuItem::with_id_and_native_icon(
        app,
        "ctx_delete",
        i18n::text(lang, Msg::CtxDelete),
        true,
        Some(NativeIcon::Remove),
        None::<&str>,
    )?;
    let trash = IconMenuItem::with_id_and_native_icon(
        app,
        "ctx_trash",
        i18n::text(lang, Msg::CtxOpenTrash),
        true,
        Some(NativeIcon::TrashEmpty),
        Some("CmdOrCtrl+Shift+T"),
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep1b = PredefinedMenuItem::separator(app)?;
    let zoom_in = MenuItem::with_id(
        app,
        "ctx_zoom_in",
        i18n::text(lang, Msg::ZoomIn),
        true,
        Some("CmdOrCtrl+="),
    )?;
    let zoom_out = MenuItem::with_id(
        app,
        "ctx_zoom_out",
        i18n::text(lang, Msg::ZoomOut),
        true,
        Some("CmdOrCtrl+-"),
    )?;
    let zoom_reset = MenuItem::with_id(
        app,
        "ctx_zoom_reset",
        i18n::text(lang, Msg::ZoomReset),
        true,
        Some("CmdOrCtrl+0"),
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let settings = MenuItem::with_id(
        app,
        "ctx_settings",
        i18n::text(lang, Msg::CtxOpenSettings),
        true,
        Some("CmdOrCtrl+,"),
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;

    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&copy];
    if let Some(copy_markdown) = &copy_markdown {
        items.push(copy_markdown);
    }
    items.push(&paste);
    if let Some((sep_img, open_image, reveal_image, copy_image)) = &image_items {
        items.push(sep_img);
        items.push(open_image);
        items.push(reveal_image);
        items.push(copy_image);
    }
    items.extend([
        &sep_format as &dyn tauri::menu::IsMenuItem<tauri::Wry>,
        &format_menu,
        &sep0,
        &pin,
        &sep1,
        &new_note,
        &arrange,
        &delete,
        &trash,
        &sep1b,
        &zoom_in,
        &zoom_out,
        &zoom_reset,
        &sep2,
        &settings,
        &sep3,
    ]);
    for ci in &color_items {
        items.push(ci as &dyn tauri::menu::IsMenuItem<tauri::Wry>);
    }

    let menu = Menu::with_items(app, &items)?;
    // popup() is blocking — shows native menu and returns after user selects or dismisses
    menu.popup(webview_win.as_ref().window().clone())?;
    Ok(())
}

/// Handle context menu events (called from menu.rs on_menu_event)
pub(crate) fn handle_context_menu_event(app: &AppHandle, event_id: &str) {
    let state: State<AppState> = app.state();
    let note_id = state.context_menu_note_id.recover().clone();
    if note_id.is_empty() {
        return;
    }
    let win_label = format!("note-{}", note_id);

    let win = app.get_webview_window(&win_label);

    match event_id {
        "ctx_pin" => {
            if let Some(w) = &win {
                let _ = w.emit_to(w.label(), "ctx-toggle-pin", ());
            }
        }
        "ctx_new" => {
            // フォーカス中の付箋ではなく、右クリックした付箋の隣に出す。macOS では
            // フォーカスしていない付箋を右クリックしてもフォーカスが移らない可能性が
            // ある（未確認）ため、フォーカスでは判定しない
            create_note_with_window(app, &state, Some(&win_label));
        }
        "ctx_arrange_notes" => {
            // ctx_new と同じ理由で、フォーカスではなく右クリックした付箋の周りに集める
            arrange_notes(app, Some(&win_label));
        }
        "ctx_delete" => {
            if confirm_delete_if_needed(app, &state, &note_id) {
                if let Err(e) = do_delete_note(&note_id, app, &state) {
                    log::error!("delete note error: {}", e);
                }
            }
        }
        "ctx_trash" => {
            open_trash_window(app);
        }
        "ctx_settings" => {
            open_settings_window(app, None);
        }
        "ctx_zoom_in" => {
            if let Some(w) = &win {
                let _ = w.emit_to(w.label(), "ctx-zoom", "in");
            }
        }
        "ctx_zoom_out" => {
            if let Some(w) = &win {
                let _ = w.emit_to(w.label(), "ctx-zoom", "out");
            }
        }
        "ctx_zoom_reset" => {
            if let Some(w) = &win {
                let _ = w.emit_to(w.label(), "ctx-zoom", "reset");
            }
        }
        "ctx_open_image" => {
            if let Some(path) = state.context_menu_image_path.recover().clone() {
                if let Err(e) = image_actions::open_image(app, &state.data_dir, &path) {
                    log::error!("open image error: {}", e);
                }
            }
        }
        "ctx_reveal_image" => {
            if let Some(path) = state.context_menu_image_path.recover().clone() {
                if let Err(e) = image_actions::reveal_image_in_finder(app, &state.data_dir, &path) {
                    log::error!("reveal image error: {}", e);
                }
            }
        }
        "ctx_copy_image" => {
            if let Some(path) = state.context_menu_image_path.recover().clone() {
                if let Err(e) = image_actions::copy_image_to_clipboard(&state.data_dir, &path) {
                    log::error!("copy image error: {}", e);
                }
            }
        }
        "ctx_copy_markdown" => {
            if let Some(w) = &win {
                let _ = w.emit_to(w.label(), "ctx-copy-markdown", ());
            }
        }
        _ if event_id.starts_with("ctx_format_") => {
            let name = event_id.trim_start_matches("ctx_format_");
            if !FORMATS.iter().any(|(f, _)| *f == name) {
                return;
            }
            if let Some(w) = &win {
                let _ = w.emit_to(w.label(), "ctx-format", name);
            }
        }
        _ if event_id.starts_with("ctx_color_") => {
            let color = event_id.trim_start_matches("ctx_color_");
            if !is_valid_color_key(color) {
                return;
            }
            let snapshot = {
                let mut notes = state.notes.recover();
                if let Some(note) = notes.iter_mut().find(|n| n.id == note_id) {
                    note.color = color.to_string();
                    Some(notes.clone())
                } else {
                    None
                }
            };
            if let Some(snap) = snapshot {
                if let Err(e) = save_notes(&state, &snap) {
                    log::error!("save notes error: {}", e);
                }
            }
            if let Some(w) = &win {
                let _ = w.emit_to(w.label(), "ctx-apply-color", color);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── color_circle ────────────────────────────────────────

    #[test]
    fn color_circle_is_16x16() {
        let img = color_circle(255, 0, 0);
        assert_eq!(img.width(), 16);
        assert_eq!(img.height(), 16);
    }

    #[test]
    fn color_circle_center_is_opaque() {
        let img = color_circle(255, 128, 0);
        // Center pixel at (7, 7)
        let i = (7 * 16 + 7) * 4;
        let rgba = img.rgba();
        assert_eq!(rgba[i], 255); // R
        assert_eq!(rgba[i + 1], 128); // G
        assert_eq!(rgba[i + 2], 0); // B
        assert_eq!(rgba[i + 3], 255); // A = fully opaque
    }

    #[test]
    fn color_circle_corner_is_transparent() {
        let img = color_circle(255, 0, 0);
        // Corner pixel at (0, 0) is outside the circle
        let rgba = img.rgba();
        assert_eq!(rgba[3], 0); // A = transparent
    }

    // ── COLOR_DEFS validation ────────────────────────────────

    #[test]
    fn color_defs_keys_are_unique() {
        let keys: Vec<&str> = COLOR_DEFS.iter().map(|c| c.key).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), keys.len(), "COLOR_DEFS has duplicate keys");
    }

    #[test]
    fn color_defs_matches_valid_color_check() {
        // All keys in COLOR_DEFS must pass the validation used in handle_context_menu_event
        for c in COLOR_DEFS {
            assert!(is_valid_color_key(c.key));
        }
        // A bogus key must not pass
        assert!(!is_valid_color_key("bogus"));
    }
}

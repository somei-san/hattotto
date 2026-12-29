use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;
use uuid::Uuid;

// ── Mutex Helper ─────────────────────────────────────────────

/// Recovers a poisoned Mutex instead of panicking.
pub(crate) trait RecoverMutex<T> {
    fn recover(&self) -> MutexGuard<'_, T>;
}

impl<T> RecoverMutex<T> for Mutex<T> {
    fn recover(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ── Color Resolution ─────────────────────────────────────────

/// Resolve "random" to a concrete color key; pass through valid keys unchanged.
pub(crate) fn resolve_color(color: &str) -> String {
    if color == "random" {
        use rand::seq::IndexedRandom;
        let keys: Vec<&str> = COLOR_DEFS.iter().map(|c| c.key).collect();
        let mut rng = rand::rng();
        keys.choose(&mut rng).unwrap().to_string()
    } else {
        color.to_string()
    }
}

/// `resolve_color` と同じだが、`"random"` のときは使われている色を避ける。
/// `used` に出てくる回数が最も少ない色の中から選ぶので、未使用の色があればそこから、
/// 全色使われていれば 2 周目として使用数の少ない色から選ばれる。
/// `COLOR_DEFS` に無いキーは数えない。
pub(crate) fn resolve_color_avoiding<'a>(
    color: &str,
    used: impl IntoIterator<Item = &'a str>,
) -> String {
    if color != "random" {
        return color.to_string();
    }
    let mut counts = [0usize; COLOR_DEFS.len()];
    for key in used {
        if let Some(i) = COLOR_DEFS.iter().position(|c| c.key == key) {
            counts[i] += 1;
        }
    }
    let min = counts.iter().copied().min().unwrap_or(0);
    let candidates: Vec<&str> = COLOR_DEFS
        .iter()
        .zip(counts)
        .filter(|(_, n)| *n == min)
        .map(|(c, _)| c.key)
        .collect();
    use rand::seq::IndexedRandom;
    candidates.choose(&mut rand::rng()).unwrap().to_string()
}

// ── Color Definitions ────────────────────────────────────────

pub(crate) struct ColorDef {
    pub key: &'static str,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

pub(crate) const COLOR_DEFS: &[ColorDef] = &[
    ColorDef {
        key: "yellow",
        r: 0xF9,
        g: 0xE9,
        b: 0x7A,
    },
    ColorDef {
        key: "blue",
        r: 0x7F,
        g: 0xB3,
        b: 0xE0,
    },
    ColorDef {
        key: "green",
        r: 0x8C,
        g: 0xC9,
        b: 0x8F,
    },
    ColorDef {
        key: "pink",
        r: 0xE8,
        g: 0x8F,
        b: 0xAB,
    },
    ColorDef {
        key: "purple",
        r: 0xC4,
        g: 0x8D,
        b: 0xD0,
    },
    ColorDef {
        key: "gray",
        r: 0xB8,
        g: 0xB8,
        b: 0xB8,
    },
];

/// `COLOR_DEFS` に実在する色キーか検証する。
pub(crate) fn is_valid_color_key(color: &str) -> bool {
    COLOR_DEFS.iter().any(|c| c.key == color)
}

/// `default_color` として妥当な値か検証する。`"random"` と `COLOR_DEFS` のキーのみを許可する。
pub(crate) fn is_valid_default_color(color: &str) -> bool {
    color == "random" || is_valid_color_key(color)
}

/// `COLOR_DEFS` 順で次の色キーを返す（末尾の次は先頭に戻る巡回）。
/// ウェルカム付箋で日本語版・英語版の色を必ず分けるために使う。
/// `COLOR_DEFS` に無いキーを渡された場合は先頭の色を返す。
pub(crate) fn next_color_key(color: &str) -> &'static str {
    match COLOR_DEFS.iter().position(|c| c.key == color) {
        Some(i) => COLOR_DEFS[(i + 1) % COLOR_DEFS.len()].key,
        None => COLOR_DEFS[0].key,
    }
}

// ── Data Model ──────────────────────────────────────────────

pub(crate) const TRASH_MAX: usize = 200;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Note {
    pub id: String,
    pub content: String,
    pub color: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default = "default_zoom")]
    pub zoom: u32,
    #[serde(default)]
    pub pinned: bool,
    /// 削除日時（Unix タイムスタンプ秒）。ゴミ箱に移動した時に設定される。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<u64>,
    /// 付箋のウィンドウの外（CLI）から本文を変えた回数。ウィンドウがその変更を知らずに
    /// 保存して消すのを防ぐ（`update_note_content`）。ウィンドウと同じ間だけ意味を持つので、
    /// ファイルには書かない
    #[serde(skip)]
    pub content_rev: u32,
}

fn default_zoom() -> u32 {
    100
}

/// 新しい付箋の既定位置（論理座標）。基準にする付箋が無いときはここから
/// 階段状にずらし、どのモニターにも入らない付箋もここへ戻す。
pub(crate) const DEFAULT_POSITION: (f64, f64) = (120.0, 120.0);

/// 新しい付箋の大きさ（論理サイズ）。設定画面のズームのプレビューも同じ大きさで開く。
pub(crate) const DEFAULT_SIZE: (f64, f64) = (280.0, 320.0);

/// zoom の許容範囲（50〜200%）にクランプする。
/// 同じ範囲を `note.js` の `changeZoom` と `settings.html` のズームのスライダーにも書いている。
pub(crate) fn clamp_zoom(zoom: u32) -> u32 {
    zoom.clamp(50, 200)
}

/// opacity の許容範囲（20〜100%）にクランプする。
pub(crate) fn clamp_opacity(opacity: u32) -> u32 {
    opacity.clamp(20, 100)
}

impl Note {
    /// 内容が空（空文字・空白のみ・改行のみを含む）かどうか。
    pub(crate) fn is_empty(&self) -> bool {
        self.content.trim().is_empty()
    }

    pub(crate) fn new(color: &str) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            content: String::new(),
            color: color.into(),
            x: DEFAULT_POSITION.0,
            y: DEFAULT_POSITION.1,
            width: DEFAULT_SIZE.0,
            height: DEFAULT_SIZE.1,
            zoom: default_zoom(),
            pinned: false,
            deleted_at: None,
            content_rev: 0,
        }
    }
}

/// 表示言語の設定値。`Auto` は OS のロケールに従う（`i18n::resolve` で解決する）。
///
/// 未知の値は `Auto` として読む。言語を追加したバージョンで保存した `settings.json` が
/// 原因で、その言語を知らないバージョンが起動できなくなるのを防ぐ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum LanguageSetting {
    #[default]
    Auto,
    Ja,
    En,
}

// `#[serde(other)]` は外部タグ形式の enum に付けられないため、`from = "String"` で
// 未知の値を `Auto` に倒す。ここの対応表はシリアライズ側（`rename_all = "lowercase"` の
// 変換名）と一致させること。食い違うと保存した値が既定値に化ける
impl From<String> for LanguageSetting {
    fn from(s: String) -> Self {
        match s.as_str() {
            "ja" => Self::Ja,
            "en" => Self::En,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Settings {
    pub default_color: String,
    pub opacity: u32,
    #[serde(default = "default_true")]
    pub bring_all_to_front: bool,
    #[serde(default = "default_true")]
    pub show_pin_button: bool,
    #[serde(default = "default_true")]
    pub show_new_button: bool,
    #[serde(default = "default_true")]
    pub show_color_button: bool,
    #[serde(default = "default_true")]
    pub show_arrange_button: bool,
    /// 操作中の付箋の下に書式バーを出すか。はじめはオフ
    #[serde(default)]
    pub show_format_bar: bool,
    #[serde(default = "default_true")]
    pub confirm_before_delete: bool,
    #[serde(default = "default_true")]
    pub show_tray_icon: bool,
    #[serde(default)]
    pub language: LanguageSetting,
    /// 新しく作る付箋のズーム（%）。⌘0 のリセット先もこの値。既存の付箋には反映しない
    #[serde(default = "default_zoom")]
    pub default_zoom: u32,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_color: "yellow".into(),
            opacity: 100,
            bring_all_to_front: true,
            show_pin_button: true,
            show_new_button: true,
            show_color_button: true,
            show_arrange_button: true,
            show_format_bar: false,
            confirm_before_delete: true,
            show_tray_icon: true,
            language: LanguageSetting::Auto,
            default_zoom: default_zoom(),
        }
    }
}

pub struct AppState {
    pub(crate) notes: Mutex<Vec<Note>>,
    pub(crate) settings: Mutex<Settings>,
    pub(crate) trash: Mutex<Vec<Note>>,
    pub(crate) last_bring_to_front: Mutex<Instant>,
    /// 最後にユーザーが選んだ（フォーカスした）付箋ウィンドウのラベル。「付箋を整列」の
    /// 基準に使う。メニューバーのアイコンから選ぶとアプリが前面に無く、どの付箋も
    /// フォーカスを持たないため、そのときの代わりになる
    pub(crate) last_focused_note: Mutex<Option<String>>,
    /// Note ID that last opened the context menu (for routing menu events)
    pub(crate) context_menu_note_id: Mutex<String>,
    /// 直近にメニューを開いた画像の相対パス（`images/...`）。画像上以外で開いた場合は `None`。
    /// `context_menu_note_id` と同じパターンで、メニューイベント側から参照する
    pub(crate) context_menu_image_path: Mutex<Option<String>>,
    /// notes.json / settings.json / trash.json を置くディレクトリ。テストでは `TempDir` を指す
    pub(crate) data_dir: PathBuf,
    /// 対応するファイルを起動時に読み込めたか。`false` は「ファイルはあるが読めなかった」を
    /// 意味する。このとき中身は既定値で初期化されるため、付箋 0 件の初回起動と混同してはならない。
    pub(crate) notes_loaded: bool,
    pub(crate) settings_loaded: bool,
    pub(crate) trash_loaded: bool,
    /// 読み込み失敗時の理由（io / serde エラーの文字列）。ログ用で、`*_loaded` が
    /// `true` のときは常に `None`。ファイルの内容（付箋本文等）は含まない
    pub(crate) notes_load_error: Option<String>,
    pub(crate) settings_load_error: Option<String>,
    pub(crate) trash_load_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── Note::new() ──

    #[test]
    fn note_new_has_uuid_format() {
        let note = Note::new("yellow");
        assert!(uuid::Uuid::parse_str(&note.id).is_ok());
    }

    #[test]
    fn note_new_defaults() {
        let note = Note::new("blue");
        assert_eq!(note.content, "");
        assert_eq!(note.color, "blue");
        assert_eq!(note.x, 120.0);
        assert_eq!(note.y, 120.0);
        assert_eq!(note.width, 280.0);
        assert_eq!(note.height, 320.0);
        assert_eq!(note.zoom, 100);
        assert!(!note.pinned);
    }

    #[test]
    fn note_new_color_reflected() {
        assert_eq!(Note::new("pink").color, "pink");
        assert_eq!(Note::new("green").color, "green");
    }

    // ── Note::is_empty() ──

    #[test]
    fn note_is_empty_for_empty_string() {
        assert!(Note::new("yellow").is_empty());
    }

    #[test]
    fn note_is_empty_for_whitespace_and_newlines_only() {
        let mut note = Note::new("yellow");
        note.content = "  \n\t\n  ".to_string();
        assert!(note.is_empty());
    }

    #[test]
    fn note_is_not_empty_with_content() {
        let mut note = Note::new("yellow");
        note.content = "hello".to_string();
        assert!(!note.is_empty());
    }

    // ── Settings::default() ──

    #[test]
    fn settings_default_values() {
        let s = Settings::default();
        assert_eq!(s.default_color, "yellow");
        assert_eq!(s.opacity, 100);
        assert!(s.bring_all_to_front);
        assert!(s.show_pin_button);
        assert!(s.show_new_button);
        assert!(s.show_color_button);
        assert!(s.show_arrange_button);
        assert!(!s.show_format_bar);
        assert!(s.confirm_before_delete);
        assert!(s.show_tray_icon);
    }

    // ── Zoom clamp ──

    #[test]
    fn zoom_clamp_below_min() {
        assert_eq!(clamp_zoom(30), 50);
    }

    #[test]
    fn zoom_clamp_above_max() {
        assert_eq!(clamp_zoom(250), 200);
    }

    #[test]
    fn zoom_clamp_within_range() {
        assert_eq!(clamp_zoom(120), 120);
    }

    // ── Opacity clamp ──

    #[test]
    fn opacity_clamp_below_min() {
        assert_eq!(clamp_opacity(10), 20);
    }

    #[test]
    fn opacity_clamp_above_max() {
        assert_eq!(clamp_opacity(150), 100);
    }

    #[test]
    fn opacity_clamp_within_range() {
        assert_eq!(clamp_opacity(75), 75);
    }

    // ── Note serde backward compat (missing zoom field) ──

    #[test]
    fn note_deserialize_without_zoom_defaults_to_100() {
        let json = r#"{"id":"old","content":"text","color":"yellow","x":0,"y":0,"width":280,"height":320}"#;
        let note: Note = serde_json::from_str(json).unwrap();
        assert_eq!(note.zoom, 100);
    }

    // ── Note::new() UUID format ──

    #[test]
    fn note_new_id_is_valid_uuid_v4() {
        let note = Note::new("blue");
        let parsed = uuid::Uuid::parse_str(&note.id).expect("should be valid UUID");
        assert_eq!(parsed.get_version(), Some(uuid::Version::Random));
    }

    // ── Settings default field-level checks ──

    #[test]
    fn settings_default_boolean_fields() {
        let s = Settings::default();
        assert!(s.bring_all_to_front);
        assert!(s.show_pin_button);
        assert!(s.show_new_button);
        assert!(s.show_color_button);
        assert!(s.show_arrange_button);
        assert!(!s.show_format_bar);
    }

    #[test]
    fn settings_default_numeric_fields() {
        let s = Settings::default();
        assert_eq!(s.opacity, 100);
    }

    // ── pinned field defaults ──

    #[test]
    fn note_new_pinned_defaults_to_false() {
        let note = Note::new("pink");
        assert!(!note.pinned);
    }

    #[test]
    fn note_deserialize_without_pinned_defaults_to_false() {
        let json = r#"{"id":"old","content":"","color":"yellow","x":0,"y":0,"width":280,"height":320,"zoom":100}"#;
        let note: Note = serde_json::from_str(json).unwrap();
        assert!(!note.pinned);
    }

    // ── TRASH_MAX ──

    #[test]
    fn trash_max_is_200() {
        assert_eq!(TRASH_MAX, 200);
    }

    // ── confirm_before_delete ──

    #[test]
    fn settings_default_confirm_before_delete_is_true() {
        let s = Settings::default();
        assert!(s.confirm_before_delete);
    }

    #[test]
    fn settings_json_roundtrip_with_confirm_before_delete() {
        let s = Settings {
            confirm_before_delete: false,
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        let loaded: Settings = serde_json::from_str(&json).unwrap();
        assert!(!loaded.confirm_before_delete);
    }

    #[test]
    fn settings_deserialize_without_confirm_before_delete_defaults_to_true() {
        let json = r#"{"default_color":"yellow","opacity":100}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert!(s.confirm_before_delete);
    }

    // ── show_tray_icon ──

    #[test]
    fn settings_deserialize_without_show_tray_icon_defaults_to_true() {
        let json = r#"{"default_color":"yellow","opacity":100}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert!(s.show_tray_icon);
    }

    #[test]
    fn settings_json_roundtrip_with_show_tray_icon() {
        let s = Settings {
            show_tray_icon: false,
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        let loaded: Settings = serde_json::from_str(&json).unwrap();
        assert!(!loaded.show_tray_icon);
    }

    // ── language ──

    #[test]
    fn settings_deserialize_without_language_defaults_to_auto() {
        let json = r#"{"default_color":"yellow","opacity":100}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.language, LanguageSetting::Auto);
    }

    #[test]
    fn settings_json_roundtrip_with_language() {
        for language in [
            LanguageSetting::Auto,
            LanguageSetting::Ja,
            LanguageSetting::En,
        ] {
            let s = Settings {
                language,
                ..Default::default()
            };
            let json = serde_json::to_string(&s).unwrap();
            let loaded: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(loaded.language, language);
        }
    }

    #[test]
    fn settings_deserialize_unknown_language_falls_back_to_auto() {
        let json = r#"{"default_color":"yellow","opacity":100,"language":"fr"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.language, LanguageSetting::Auto);
    }

    #[test]
    fn language_setting_serializes_as_lowercase() {
        assert_eq!(
            serde_json::to_string(&LanguageSetting::Auto).unwrap(),
            "\"auto\""
        );
        assert_eq!(
            serde_json::to_string(&LanguageSetting::Ja).unwrap(),
            "\"ja\""
        );
        assert_eq!(
            serde_json::to_string(&LanguageSetting::En).unwrap(),
            "\"en\""
        );
    }

    // ── resolve_color ──

    #[test]
    fn resolve_color_known_key_passthrough() {
        for c in COLOR_DEFS {
            assert_eq!(resolve_color(c.key), c.key);
        }
    }

    #[test]
    fn resolve_color_random_returns_valid_key() {
        let result = resolve_color("random");
        assert!(
            COLOR_DEFS.iter().any(|c| c.key == result),
            "resolve_color(\"random\") returned unknown key: {result}"
        );
    }

    // ── resolve_color_avoiding ──

    #[test]
    fn resolve_color_avoiding_picks_the_only_unused_color() {
        // 6 色中 5 色が使われていれば、ランダムでも残りの 1 色に決まる
        let used = ["yellow", "blue", "green", "pink", "purple"];
        for _ in 0..50 {
            assert_eq!(resolve_color_avoiding("random", used), "gray");
        }
    }

    #[test]
    fn resolve_color_avoiding_never_picks_a_used_color_while_unused_remain() {
        let used = ["yellow", "blue"];
        for _ in 0..100 {
            let c = resolve_color_avoiding("random", used);
            assert!(is_valid_color_key(&c), "unknown key: {c}");
            assert!(!used.contains(&c.as_str()), "picked used color: {c}");
        }
    }

    #[test]
    fn resolve_color_avoiding_starts_second_round_when_all_used() {
        // 全色使用済みなら 2 周目。使用数が最も少ない色（yellow 以外）から選ぶ
        let used = [
            "yellow", "yellow", "blue", "green", "pink", "purple", "gray",
        ];
        for _ in 0..100 {
            let c = resolve_color_avoiding("random", used);
            assert!(is_valid_color_key(&c), "unknown key: {c}");
            assert_ne!(c, "yellow");
        }
    }

    #[test]
    fn resolve_color_avoiding_skips_every_most_used_color() {
        // 2 周目で yellow と blue だけ 2 回ずつ使われていれば、どちらも選ばない
        let used = [
            "yellow", "yellow", "blue", "blue", "green", "pink", "purple", "gray",
        ];
        for _ in 0..100 {
            let c = resolve_color_avoiding("random", used);
            assert!(c != "yellow" && c != "blue", "picked most-used color: {c}");
        }
    }

    #[test]
    fn resolve_color_avoiding_ignores_unknown_used_keys() {
        let used = ["bogus", "yellow", "blue", "green", "pink", "purple"];
        for _ in 0..50 {
            assert_eq!(resolve_color_avoiding("random", used), "gray");
        }
    }

    #[test]
    fn resolve_color_avoiding_passes_through_fixed_color() {
        // 固定色の設定では使用状況に関わらずその色を使う
        let used = ["yellow"];
        assert_eq!(resolve_color_avoiding("yellow", used), "yellow");
    }

    #[test]
    fn resolve_color_unknown_key_passthrough() {
        // 不明なキーはそのまま返す（バリデーションは呼び出し側が行う）
        assert_eq!(resolve_color("bogus"), "bogus");
    }

    // ── is_valid_default_color ──

    #[test]
    fn is_valid_default_color_accepts_random() {
        assert!(is_valid_default_color("random"));
    }

    #[test]
    fn is_valid_default_color_accepts_color_defs_keys() {
        for c in COLOR_DEFS {
            assert!(is_valid_default_color(c.key));
        }
    }

    #[test]
    fn is_valid_default_color_rejects_unknown_key() {
        assert!(!is_valid_default_color("bogus"));
    }

    // ── next_color_key ──

    #[test]
    fn next_color_key_returns_the_following_color() {
        assert_eq!(next_color_key("yellow"), "blue");
        assert_eq!(next_color_key("blue"), "green");
    }

    #[test]
    fn next_color_key_wraps_from_last_to_first() {
        assert_eq!(next_color_key("gray"), "yellow");
    }

    #[test]
    fn next_color_key_differs_from_input_for_every_color_def() {
        for c in COLOR_DEFS {
            assert_ne!(next_color_key(c.key), c.key);
        }
    }

    #[test]
    fn next_color_key_falls_back_to_first_color_for_unknown_key() {
        assert_eq!(next_color_key("bogus"), COLOR_DEFS[0].key);
    }
}

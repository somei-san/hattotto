use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

use crate::model::{is_valid_default_color, AppState, RecoverMutex};
use crate::persistence::atomic_write;
use crate::window::add_note_with_window;

/// 受け箱に依頼があることをアプリに知らせる起動時引数（CLI の `add` が付ける）
pub(crate) const PROCESS_INBOX_ARG: &str = "--process-inbox";

/// CLI からの「この付箋を足して」という依頼。`inbox/<id>.json` に 1 件ずつ置く。
/// アプリは付箋を保存できてからファイルを消すので、消えたことが完了の合図になる。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct NoteRequest {
    /// 作る付箋の id。同じ依頼を 2 回処理しても付箋が増えないよう、頼む側が決める
    pub id: String,
    pub content: String,
    /// 色キーか `"random"`。無ければ設定のデフォルトカラー
    #[serde(default)]
    pub color: Option<String>,
}

impl NoteRequest {
    pub(crate) fn new(content: String, color: Option<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            content,
            color,
        }
    }

    fn is_valid(&self) -> bool {
        Uuid::parse_str(&self.id).is_ok() && self.color.iter().all(|c| is_valid_default_color(c))
    }
}

fn inbox_dir(dir: &Path) -> PathBuf {
    dir.join("inbox")
}

/// 依頼を受け箱に置き、そのファイルのパスを返す
pub(crate) fn submit(dir: &Path, request: &NoteRequest) -> Result<PathBuf, String> {
    let path = inbox_dir(dir).join(format!("{}.json", request.id));
    let json = serde_json::to_string(request).map_err(|e| e.to_string())?;
    atomic_write(&path, &json)?;
    Ok(path)
}

/// 処理待ちの依頼を、置かれた順に返す。読めないファイルは `.rejected` に改名して外す
/// （消すと本文が失われ、残すと起動のたびに失敗し続ける）。
pub(crate) fn pending(dir: &Path) -> Vec<(PathBuf, NoteRequest)> {
    let Ok(entries) = fs::read_dir(inbox_dir(dir)) else {
        return Vec::new();
    };
    // 書きかけの `<id>.json.tmp.<pid>` は拡張子が違うので拾わない
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());

    let mut requests = Vec::new();
    for path in paths {
        let request = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<NoteRequest>(&s).ok())
            .filter(NoteRequest::is_valid);
        match request {
            Some(request) => requests.push((path, request)),
            None => {
                log::error!("invalid inbox request: {}", path.display());
                let _ = fs::rename(&path, path.with_extension("rejected"));
            }
        }
    }
    requests
}

/// 受け箱の依頼から付箋を作る。メインスレッドで呼ぶこと。
pub(crate) fn process(app: &AppHandle) {
    let state = app.state::<AppState>();
    for (path, request) in pending(&state.data_dir) {
        if !is_known(&state, &request.id) {
            if let Err(e) = add_note_with_window(app, &state, &request) {
                // ファイルを残して CLI に失敗と分からせる
                log::error!("save notes error: {e}");
                continue;
            }
        }
        if let Err(e) = fs::remove_file(&path) {
            log::error!("Failed to remove inbox request {}: {e}", path.display());
        }
    }
}

fn is_known(state: &AppState, id: &str) -> bool {
    state.notes.recover().iter().any(|n| n.id == id)
        || state.trash.recover().iter().any(|n| n.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submitted_request_becomes_pending() {
        let dir = tempfile::tempdir().unwrap();
        assert!(pending(dir.path()).is_empty());
        let request = NoteRequest::new("買い物\n- 牛乳".into(), Some("blue".into()));
        let path = submit(dir.path(), &request).unwrap();
        assert_eq!(pending(dir.path()), vec![(path, request)]);
    }

    #[test]
    fn half_written_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(inbox_dir(dir.path())).unwrap();
        let tmp = inbox_dir(dir.path()).join("a.json.tmp.123");
        fs::write(&tmp, "{").unwrap();
        assert!(pending(dir.path()).is_empty());
        assert!(tmp.exists());
    }

    #[test]
    fn invalid_requests_are_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let bad_color = NoteRequest::new("x".into(), Some("red".into()));
        let mut bad_id = NoteRequest::new("x".into(), None);
        bad_id.id = "not-a-uuid".into();
        for request in [&bad_color, &bad_id] {
            let path = submit(dir.path(), request).unwrap();
            assert!(pending(dir.path()).is_empty());
            assert!(!path.exists());
            assert!(path.with_extension("rejected").exists());
        }
    }
}

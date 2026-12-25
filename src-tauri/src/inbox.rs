use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

use crate::commands::do_delete_note;
use crate::model::{is_valid_default_color, AppState, RecoverMutex};
use crate::note_edit::{edit_note_data, set_checked, CheckTarget, ExternalEdit};
use crate::persistence::atomic_write;
use crate::window::add_note_with_window;

/// 受け箱に依頼があることをアプリに知らせる起動時引数（CLI が付ける）
pub(crate) const PROCESS_INBOX_ARG: &str = "--process-inbox";

const PROCESSING: &str = "processing";
const FAILED: &str = "failed";

/// CLI からの依頼。`inbox/` に 1 件ずつ置き、状態は拡張子で表す。
///
/// - `<依頼の id>.json` — 依頼が置かれた。この間は CLI が消して取り消せる
/// - `<依頼の id>.processing` — アプリが受け取った。取り消せない
/// - 無い — 保存できた
/// - `<依頼の id>.failed` — できなかった
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Request {
    Add(NoteRequest),
    /// 本文をまるごと置き換える
    Edit {
        id: String,
        content: String,
    },
    Check {
        id: String,
        target: CheckTarget,
        checked: bool,
    },
    /// ゴミ箱へ移す
    Delete {
        id: String,
    },
}

/// 足す付箋の中身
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
pub(crate) fn submit(dir: &Path, request: &Request) -> Result<PathBuf, String> {
    let path = inbox_dir(dir).join(format!("{}.json", Uuid::new_v4()));
    let json = serde_json::to_string(request).map_err(|e| e.to_string())?;
    atomic_write(&path, &json)?;
    Ok(path)
}

/// CLI から見た依頼の結果
#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    Waiting,
    Saved,
    Failed,
}

pub(crate) fn outcome(path: &Path) -> Outcome {
    // 依頼 → 受け取り → 結果の順に見る。逆だと、見ている間に進んだ依頼を「無い」と取り違える
    if path.exists() || path.with_extension(PROCESSING).exists() {
        Outcome::Waiting
    } else if path.with_extension(FAILED).exists() {
        Outcome::Failed
    } else {
        Outcome::Saved
    }
}

/// まだアプリが受け取っていない依頼を取り消す。受け取ったあとなら `false`。
pub(crate) fn cancel(path: &Path) -> bool {
    fs::remove_file(path).is_ok()
}

/// 処理待ちの依頼のファイルを、置かれた順に返す。
/// `.processing` も含めるのは、処理の途中でアプリが落ちた依頼をやり直すため
/// （処理はメインスレッドで直列に進むので、処理中のものがここに現れることはない）。
pub(crate) fn pending(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(inbox_dir(dir)) else {
        return Vec::new();
    };
    // 書きかけの `<id>.json.tmp.<pid>` は拡張子が違うので拾わない
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|ext| ext == "json" || ext == PROCESSING)
        })
        .collect();
    paths.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
    paths
}

/// 受け箱の依頼を実行する。メインスレッドで呼ぶこと。
pub(crate) fn process(app: &AppHandle) {
    let state = app.state::<AppState>();
    process_with(&state.data_dir, |request| match request {
        Request::Add(note) if is_known(&state, &note.id) => Ok(()),
        Request::Add(note) => add_note_with_window(app, &state, note),
        Request::Edit { id, content } => {
            let edited = edit_note_data(&state, id, |_| Ok(content.clone()))?;
            notify_window(app, id, edited);
            Ok(())
        }
        Request::Check {
            id,
            target,
            checked,
        } => {
            let edited = edit_note_data(&state, id, |content| {
                set_checked(content, target, *checked)
                    .map(|(content, _)| content)
                    // 元のエラー文は本文を含みうるので、ログに出る文言からは落とす
                    .map_err(|_| "checkbox not found".into())
            })?;
            notify_window(app, id, edited);
            Ok(())
        }
        // ゴミ箱から戻せるので、確認ダイアログは出さない
        Request::Delete { id } => do_delete_note(id, app, &state),
    });
}

/// 開いている付箋に、本文が外から変わったことを知らせる
fn notify_window(app: &AppHandle, id: &str, edited: Option<ExternalEdit>) {
    let Some(edited) = edited else { return };
    let label = format!("note-{id}");
    if let Err(e) = app.emit_to(&label, "note-content-edited", edited) {
        log::error!("Failed to notify {label} of an edit: {e}");
    }
}

/// 依頼を 1 件ずつ受け取り、`run` の結果をファイルに残す
fn process_with(dir: &Path, mut run: impl FnMut(&Request) -> Result<(), String>) {
    for path in pending(dir) {
        let claimed = path.with_extension(PROCESSING);
        // 改名できなければ、CLI が直前に取り消している
        if fs::rename(&path, &claimed).is_err() {
            continue;
        }
        let result = read_request(&claimed).and_then(|request| run(&request));
        let cleaned = match &result {
            Ok(()) => fs::remove_file(&claimed),
            Err(e) => {
                log::error!("inbox request failed: {} ({e})", path.display());
                fs::rename(&claimed, path.with_extension(FAILED))
            }
        };
        if let Err(e) = cleaned {
            log::error!("Failed to finish inbox request {}: {e}", path.display());
        }
    }
}

fn read_request(path: &Path) -> Result<Request, String> {
    let json = fs::read_to_string(path).map_err(|e| e.to_string())?;
    // serde のエラー文は本文を含みうるので、ログに出る文言には種別だけを入れる
    let request: Request =
        serde_json::from_str(&json).map_err(|e| format!("{:?} error", e.classify()))?;
    if let Request::Add(note) = &request {
        if !note.is_valid() {
            return Err("invalid id or color".into());
        }
    }
    Ok(request)
}

fn is_known(state: &AppState, id: &str) -> bool {
    state.notes.recover().iter().any(|n| n.id == id)
        || state.trash.recover().iter().any(|n| n.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submit_new(dir: &Path, content: &str) -> (PathBuf, Request) {
        let request = Request::Add(NoteRequest::new(content.into(), Some("blue".into())));
        (submit(dir, &request).unwrap(), request)
    }

    #[test]
    fn saved_request_disappears() {
        let dir = tempfile::tempdir().unwrap();
        let (path, request) = submit_new(dir.path(), "買い物\n- 牛乳");
        assert_eq!(outcome(&path), Outcome::Waiting);
        let mut added = Vec::new();
        process_with(dir.path(), |r| {
            assert_eq!(outcome(&path), Outcome::Waiting);
            assert!(!cancel(&path), "受け取ったあとは取り消せない");
            added.push(r.clone());
            Ok(())
        });
        assert_eq!(added, [request]);
        assert_eq!(outcome(&path), Outcome::Saved);
        assert!(pending(dir.path()).is_empty());
    }

    #[test]
    fn edits_survive_the_inbox_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let id = || "a".to_string();
        let requests = [
            Request::Edit {
                id: id(),
                content: "- [ ] 牛乳".into(),
            },
            Request::Check {
                id: id(),
                target: CheckTarget::Text("牛乳".into()),
                checked: true,
            },
            Request::Check {
                id: id(),
                target: CheckTarget::Line(1),
                checked: false,
            },
            Request::Delete { id: id() },
        ];
        // 同じ付箋への依頼が続いても、前の依頼のファイルを上書きしない
        for (i, request) in requests.iter().enumerate() {
            let path = submit(dir.path(), request).unwrap();
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(i as u64);
            fs::File::options()
                .append(true)
                .open(path)
                .unwrap()
                .set_modified(time)
                .unwrap();
        }
        let mut seen = Vec::new();
        process_with(dir.path(), |r| {
            seen.push(r.clone());
            Ok(())
        });
        assert_eq!(seen, requests);
    }

    #[test]
    fn unsaved_request_is_reported_and_not_retried() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = submit_new(dir.path(), "x");
        process_with(dir.path(), |_| Err("disk full".into()));
        assert_eq!(outcome(&path), Outcome::Failed);
        process_with(dir.path(), |_| {
            panic!("失敗を伝えた依頼をやり直してはいけない")
        });
    }

    #[test]
    fn invalid_requests_fail() {
        let dir = tempfile::tempdir().unwrap();
        let bad_color = NoteRequest::new("x".into(), Some("red".into()));
        let mut bad_id = NoteRequest::new("x".into(), None);
        bad_id.id = "not-a-uuid".into();
        for request in [bad_color, bad_id] {
            let path = submit(dir.path(), &Request::Add(request)).unwrap();
            process_with(dir.path(), |_| {
                panic!("不正な依頼から付箋を作ってはいけない")
            });
            assert_eq!(outcome(&path), Outcome::Failed);
        }
    }

    #[test]
    fn cancelled_request_is_not_processed() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = submit_new(dir.path(), "x");
        assert!(cancel(&path));
        process_with(dir.path(), |_| panic!("取り消した依頼を処理してはいけない"));
    }

    #[test]
    fn interrupted_request_is_picked_up_again() {
        let dir = tempfile::tempdir().unwrap();
        let (path, request) = submit_new(dir.path(), "x");
        fs::rename(&path, path.with_extension(PROCESSING)).unwrap();
        let mut added = Vec::new();
        process_with(dir.path(), |r| {
            added.push(r.clone());
            Ok(())
        });
        assert_eq!(added, [request]);
    }

    #[test]
    fn half_written_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(inbox_dir(dir.path())).unwrap();
        fs::write(inbox_dir(dir.path()).join("a.json.tmp.123"), "{").unwrap();
        assert!(pending(dir.path()).is_empty());
    }
}

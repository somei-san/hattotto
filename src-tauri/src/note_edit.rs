use serde::{Deserialize, Serialize};

use crate::model::{AppState, RecoverMutex};
use crate::persistence::save_notes;

/// どのチェックボックスを指すか
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CheckTarget {
    /// 本文の行番号（1 始まり）
    Line(usize),
    /// 項目の文字。全体が一致する項目が無ければ、一部に含む項目を探す
    Text(String),
}

struct Checkbox<'a> {
    /// 本文の行番号（0 始まり）
    line: usize,
    /// 行の中で `[` の次の 1 文字が始まるバイト位置
    mark: usize,
    text: &'a str,
}

/// チェックを付け外しした本文と、その行を返す。
/// エラー文は付箋の本文を含みうるので、ログには出さないこと。
pub(crate) fn set_checked(
    content: &str,
    target: &CheckTarget,
    checked: bool,
) -> Result<(String, String), String> {
    let mut lines: Vec<String> = content.split('\n').map(Into::into).collect();
    let (line, mark) = {
        let boxes = checkboxes(content);
        let found = find_checkbox(&boxes, target)?;
        (found.line, found.mark)
    };
    let text = &mut lines[line];
    let end = mark + text[mark..].chars().next().map_or(0, char::len_utf8);
    // 付いているチェックは `[X]` でも書き換えない
    if text[mark..end].eq_ignore_ascii_case("x") != checked {
        text.replace_range(mark..end, if checked { "x" } else { " " });
    }
    let changed = text.clone();
    Ok((lines.join("\n"), changed))
}

fn find_checkbox<'a>(
    boxes: &'a [Checkbox<'a>],
    target: &CheckTarget,
) -> Result<&'a Checkbox<'a>, String> {
    let text = match target {
        CheckTarget::Line(number) => {
            return boxes
                .iter()
                .find(|b| b.line + 1 == *number)
                .ok_or_else(|| format!("line {number} is not a checkbox"));
        }
        CheckTarget::Text(text) => text.trim(),
    };
    let mut matches: Vec<&Checkbox> = boxes.iter().filter(|b| b.text == text).collect();
    if matches.is_empty() {
        matches = boxes.iter().filter(|b| b.text.contains(text)).collect();
    }
    match matches.as_slice() {
        [] => Err(format!("no checkbox matches: {text}")),
        [found] => Ok(found),
        _ => {
            let numbers: Vec<String> = matches.iter().map(|b| (b.line + 1).to_string()).collect();
            Err(format!(
                "more than one checkbox matches: {text} (choose one with --line: {})",
                numbers.join(", ")
            ))
        }
    }
}

/// 付箋の表示でチェックボックスになる行を集める。判定は `src/markdown.js` の
/// `classifyLine` / `scanFenceRanges` に合わせる（コードブロックの中は対象外）
fn checkboxes(content: &str) -> Vec<Checkbox<'_>> {
    let lines: Vec<&str> = content.split('\n').collect();
    let is_fence = |line: &str| {
        line.strip_prefix("```")
            .is_some_and(|rest| rest.trim().is_empty())
    };
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if is_fence(lines[i]) {
            // 閉じていないフェンスは、ただの文字の行として表示される
            if let Some(len) = lines[i + 1..].iter().position(|line| is_fence(line)) {
                i += len + 2;
                continue;
            }
        }
        if let Some((mark, text)) = parse_checkbox(lines[i]) {
            found.push(Checkbox {
                line: i,
                mark,
                text,
            });
        }
        i += 1;
    }
    found
}

fn parse_checkbox(line: &str) -> Option<(usize, &str)> {
    // contenteditable はノーブレークスペースを入れることがあり、表示では空白と同じに扱う
    let is_space = |c: char| c == ' ' || c == '\u{a0}';
    let rest = line
        .trim_start_matches(is_space)
        .strip_prefix(['-', '*'])?
        .strip_prefix(is_space)?
        .strip_prefix('[')?;
    let mark = line.len() - rest.len();
    let text = rest
        .strip_prefix(|c| is_space(c) || c == 'x' || c == 'X')?
        .strip_prefix(']')?
        .strip_prefix(is_space)?;
    Some((mark, text.trim()))
}

/// 付箋のウィンドウの外（CLI）から本文を変えたことの知らせ。開いているウィンドウは
/// これを受けて、まだ保存していない入力と合わせる（`note.js` の `applyExternalEdits`）
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct ExternalEdit {
    /// 変える前の本文
    pub base: String,
    pub content: String,
    /// 変えたあとの `Note::content_rev`
    pub rev: u32,
}

/// 付箋の本文を書き換えて保存する。変わらなければ `None`。
///
/// `delete_note_data` と同じく、保存できてからメモリへ反映する。メインスレッドで呼ぶこと。
pub(crate) fn edit_note_data(
    state: &AppState,
    id: &str,
    edit: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Option<ExternalEdit>, String> {
    let mut snapshot = state.notes.recover().clone();
    let note = snapshot
        .iter_mut()
        .find(|n| n.id == id)
        .ok_or_else(|| format!("note not found: {id}"))?;
    let content = edit(&note.content)?;
    if content == note.content {
        return Ok(None);
    }
    note.content_rev += 1;
    let edited = ExternalEdit {
        base: std::mem::replace(&mut note.content, content.clone()),
        content,
        rev: note.content_rev,
    };
    save_notes(state, &snapshot)?;
    *state.notes.recover() = snapshot;
    Ok(Some(edited))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> CheckTarget {
        CheckTarget::Text(s.into())
    }

    fn check(content: &str, target: &CheckTarget, checked: bool) -> Result<String, String> {
        set_checked(content, target, checked).map(|(content, _)| content)
    }

    #[test]
    fn checks_and_unchecks_by_text() {
        let content = "# 買い物\n- [ ] 牛乳\n  * [x] 低温殺菌\n- [ ] 卵";
        assert_eq!(
            set_checked(content, &text("牛乳"), true).unwrap(),
            (
                "# 買い物\n- [x] 牛乳\n  * [x] 低温殺菌\n- [ ] 卵".into(),
                "- [x] 牛乳".into()
            )
        );
        assert_eq!(
            check(content, &text("低温"), false).unwrap(),
            "# 買い物\n- [ ] 牛乳\n  * [ ] 低温殺菌\n- [ ] 卵"
        );
    }

    #[test]
    fn repeating_a_check_changes_nothing() {
        let content = "- [X] a\n- [ ] b";
        assert_eq!(check(content, &text("a"), true).unwrap(), content);
        assert_eq!(check(content, &text("b"), false).unwrap(), content);
    }

    #[test]
    fn exact_match_wins_and_ambiguity_is_an_error() {
        let content = "- [ ] 牛乳\n- [ ] 牛乳パック\n- [ ] 牛乳瓶";
        assert_eq!(
            check(content, &text("牛乳"), true).unwrap(),
            "- [x] 牛乳\n- [ ] 牛乳パック\n- [ ] 牛乳瓶"
        );
        let error = check("- [ ] a1\nx\n- [ ] a2", &text("a"), true).unwrap_err();
        assert!(error.contains("--line: 1, 3"), "{error}");
        assert!(check(content, &text("卵"), true).is_err());
    }

    #[test]
    fn checks_by_line_number() {
        let content = "見出し\n- [ ] a\n- [ ] a";
        assert_eq!(
            check(content, &CheckTarget::Line(3), true).unwrap(),
            "見出し\n- [ ] a\n- [x] a"
        );
        for line in [0, 1, 4] {
            assert!(check(content, &CheckTarget::Line(line), true).is_err());
        }
    }

    #[test]
    fn only_lines_shown_as_checkboxes_count() {
        let content = "```\n- [ ] a\n```\n- [ ] a\n-[ ] a\n- [ ]a\n- a";
        assert_eq!(
            check(content, &text("a"), true).unwrap(),
            "```\n- [ ] a\n```\n- [x] a\n-[ ] a\n- [ ]a\n- a"
        );
        // 閉じていないフェンスの下は、ふつうに表示される
        assert_eq!(
            check("```\n- [ ] a", &text("a"), true).unwrap(),
            "```\n- [x] a"
        );
    }

    #[test]
    fn accepts_no_break_spaces() {
        assert_eq!(
            check("-\u{a0}[\u{a0}]\u{a0}a", &text("a"), true).unwrap(),
            "-\u{a0}[x]\u{a0}a"
        );
    }
}

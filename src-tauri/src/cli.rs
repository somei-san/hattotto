use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};

use crate::autostart::AUTOSTART_ARG;
use crate::inbox::{self, NoteRequest, Outcome, Request, PROCESS_INBOX_ARG};
use crate::model::{is_valid_default_color, Note, COLOR_DEFS};
use crate::note_edit::{set_checked, CheckTarget};
use crate::persistence::{self, load_notes, Loaded};

const USAGE: &str = "\
Hattotto - sticky notes on the Mac desktop
People and AI agents can read and change the user's notes with these commands.

Usage:
  hattotto list [--json]                 List notes
  hattotto show <id> [--json]            Print a note (a unique prefix of the id is enough)
  hattotto add [--color <color>] <text>  Add a note
  hattotto add [--color <color>] -       Add a note, reading the text from stdin
  hattotto edit <id> <text>              Replace the text of a note (- reads stdin)
  hattotto check <id> <item>             Tick a checkbox (part of its text is enough)
  hattotto check <id> --line <n>         Tick the checkbox on the nth line of the note
  hattotto uncheck <id> <item>           Untick a checkbox (--line works too)
  hattotto delete <id>                   Move a note to the trash
  hattotto --help | --version

Notes are Markdown, and a checkbox is a line like: - [ ] Buy milk
Use check / uncheck to change a checkbox. edit replaces the whole note, so run
show first and pass the full text back. delete does not ask for confirmation.

Without a command, the app itself starts.
Colors: yellow, blue, green, pink, purple, gray, random (default: the app's setting)
";

/// アプリに変更を頼んでから、保存を待つ時間。アプリが起動していないときは
/// 起動から始まるので、その分も含めて長めに取る
const APP_TIMEOUT: Duration = Duration::from_secs(20);
const APP_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// `list` に出す本文の 1 行目の最大文字数
const SUMMARY_MAX_CHARS: usize = 60;

#[derive(Debug, PartialEq)]
pub(crate) enum Command {
    Help,
    Version,
    List {
        json: bool,
    },
    Show {
        id: String,
        json: bool,
    },
    /// `text` が `None` なら標準入力から読む
    Add {
        text: Option<String>,
        color: Option<String>,
    },
    /// `text` が `None` なら標準入力から読む
    Edit {
        id: String,
        text: Option<String>,
    },
    Check {
        id: String,
        target: CheckTarget,
        checked: bool,
    },
    Delete {
        id: String,
    },
}

/// 起動引数（実行ファイル名を除く）を解釈する。`Ok(None)` はアプリとしての起動。
///
/// 見知らぬ引数はエラーにする。アプリとして起動すると、打ち間違えたエージェントが
/// 終わらないコマンドを待ち続けることになる。
pub(crate) fn parse(args: &[String]) -> Result<Option<Command>, String> {
    let Some((name, rest)) = args.split_first() else {
        return Ok(None);
    };
    match name.as_str() {
        "help" | "--help" | "-h" => Ok(Some(Command::Help)),
        "--version" | "-V" => Ok(Some(Command::Version)),
        "list" => {
            let (json, words) = take_json_flag(rest)?;
            if let Some(extra) = words.first() {
                return Err(format!("unexpected argument: {extra}"));
            }
            Ok(Some(Command::List { json }))
        }
        "show" => {
            let (json, words) = take_json_flag(rest)?;
            match words.as_slice() {
                [id] if !id.is_empty() => Ok(Some(Command::Show {
                    id: id.clone(),
                    json,
                })),
                _ => Err("show takes exactly one note id".into()),
            }
        }
        "add" => parse_add(rest).map(Some),
        "edit" => parse_edit(rest).map(Some),
        "check" => parse_check(rest, true).map(Some),
        "uncheck" => parse_check(rest, false).map(Some),
        "delete" => match parse_words(rest, None)?.1.as_slice() {
            [Word::Text(id)] if !id.is_empty() => Ok(Some(Command::Delete { id: id.clone() })),
            _ => Err("delete takes exactly one note id".into()),
        },
        // `-psn_` は、古い macOS の Finder が起動時に付ける
        flag if flag == AUTOSTART_ARG || flag == PROCESS_INBOX_ARG || flag.starts_with("-psn_") => {
            Ok(None)
        }
        other => Err(format!("unknown command: {other}")),
    }
}

fn take_json_flag(args: &[String]) -> Result<(bool, Vec<String>), String> {
    let mut json = false;
    let mut words = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option: {flag}")),
            _ => words.push(arg.clone()),
        }
    }
    Ok((json, words))
}

#[derive(Debug, PartialEq)]
enum Word {
    /// `-`（標準入力から読む）
    Stdin,
    Text(String),
}

/// 本文を取るコマンドの引数を、`option` の値とそれ以外に分ける
fn parse_words(
    args: &[String],
    option: Option<&str>,
) -> Result<(Option<String>, Vec<Word>), String> {
    let mut value = None;
    let mut words = Vec::new();
    let mut options_ended = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            _ if options_ended => words.push(Word::Text(arg.clone())),
            "--" => options_ended = true,
            flag if Some(flag) == option => {
                let next = iter.next().ok_or(format!("{flag} needs a value"))?;
                value = Some(next.clone());
            }
            "-" => words.push(Word::Stdin),
            // 「- 牛乳」のような箇条書きの本文は、空白を含むのでオプションと区別できる
            flag if flag.starts_with('-') && !flag.contains(char::is_whitespace) => {
                return Err(format!(
                    "unknown option: {flag} (put -- before text starting with -)"
                ));
            }
            _ => words.push(Word::Text(arg.clone())),
        }
    }
    Ok((value, words))
}

fn parse_add(args: &[String]) -> Result<Command, String> {
    let (color, words) = parse_words(args, Some("--color"))?;
    if let Some(color) = color.as_ref().filter(|c| !is_valid_default_color(c)) {
        let keys: Vec<&str> = COLOR_DEFS.iter().map(|c| c.key).collect();
        return Err(format!(
            "unknown color: {color} (use {}, random)",
            keys.join(", ")
        ));
    }
    let text = match words.as_slice() {
        [] | [Word::Stdin] => None,
        [Word::Text(text)] => Some(text.clone()),
        _ => return Err("add takes one text argument (quote text containing spaces)".into()),
    };
    Ok(Command::Add { text, color })
}

fn parse_edit(args: &[String]) -> Result<Command, String> {
    let (_, words) = parse_words(args, None)?;
    let (id, text) = match words.as_slice() {
        [Word::Text(id)] | [Word::Text(id), Word::Stdin] => (id, None),
        [Word::Text(id), Word::Text(text)] => (id, Some(text.clone())),
        _ => {
            return Err(
                "edit takes a note id and one text argument (quote text containing spaces)".into(),
            )
        }
    };
    if id.is_empty() {
        return Err("the note id is empty".into());
    }
    Ok(Command::Edit {
        id: id.clone(),
        text,
    })
}

fn parse_check(args: &[String], checked: bool) -> Result<Command, String> {
    let (line, words) = parse_words(args, Some("--line"))?;
    let (id, target) = match (words.as_slice(), line) {
        ([Word::Text(id)], Some(line)) => {
            let number = line
                .parse()
                .map_err(|_| format!("--line needs a line number: {line}"))?;
            (id, CheckTarget::Line(number))
        }
        ([Word::Text(id), Word::Text(text)], None) if !text.trim().is_empty() => {
            (id, CheckTarget::Text(text.clone()))
        }
        _ => {
            let name = if checked { "check" } else { "uncheck" };
            return Err(format!(
                "{name} takes a note id and either the text of an item or --line <n>"
            ));
        }
    };
    if id.is_empty() {
        return Err("the note id is empty".into());
    }
    Ok(Command::Check {
        id: id.clone(),
        target,
        checked,
    })
}

/// CLI として呼ばれていれば実行し、終了コードを返す。アプリとしての起動なら `None`。
pub(crate) fn run(args: &[String]) -> Option<i32> {
    let command = match parse(args) {
        Ok(None) => return None,
        Ok(Some(command)) => command,
        Err(e) => {
            eprintln!("hattotto: {e}\n\n{USAGE}");
            return Some(2);
        }
    };
    match execute(command) {
        Ok(output) => {
            // `| head` のように読み手が先に閉じても panic しないよう、書き込みの失敗は無視する
            let _ = io::stdout().write_all(output.as_bytes());
            Some(0)
        }
        Err(e) => {
            eprintln!("hattotto: {e}");
            Some(1)
        }
    }
}

fn execute(command: Command) -> Result<String, String> {
    match command {
        Command::Help => Ok(USAGE.into()),
        Command::Version => Ok(format!("hattotto {}\n", env!("CARGO_PKG_VERSION"))),
        Command::List { json } => {
            let notes = read_notes(&persistence::data_dir())?;
            if json {
                to_json(&notes)
            } else {
                Ok(format_list(&notes))
            }
        }
        Command::Show { id, json } => {
            let notes = read_notes(&persistence::data_dir())?;
            let note = find_note(&notes, &id)?;
            if json {
                to_json(note)
            } else {
                Ok(format!("{}\n", note.content))
            }
        }
        Command::Add { text, color } => {
            let request = NoteRequest::new(read_text(text)?, color);
            let id = request.id.clone();
            ask_app(&persistence::data_dir(), &Request::Add(request))?;
            Ok(format!("{id}\n"))
        }
        // 以下は、間違った指定をアプリに頼む前に CLI で断る。変わらないなら頼みもしない
        Command::Edit { id, text } => {
            let dir = persistence::data_dir();
            let notes = read_notes(&dir)?;
            let note = find_note(&notes, &id)?;
            let content = read_text(text)?;
            if content != note.content {
                let id = note.id.clone();
                ask_app(&dir, &Request::Edit { id, content })?;
            }
            Ok(format!("{}\n", note.id))
        }
        Command::Check {
            id,
            target,
            checked,
        } => {
            let dir = persistence::data_dir();
            let notes = read_notes(&dir)?;
            let note = find_note(&notes, &id)?;
            let (content, line) = set_checked(&note.content, &target, checked)?;
            if content != note.content {
                let request = Request::Check {
                    id: note.id.clone(),
                    target,
                    checked,
                };
                ask_app(&dir, &request)?;
            }
            Ok(format!("{}\n", line.trim_start()))
        }
        Command::Delete { id } => {
            let dir = persistence::data_dir();
            let notes = read_notes(&dir)?;
            let id = find_note(&notes, &id)?.id.clone();
            ask_app(&dir, &Request::Delete { id: id.clone() })?;
            Ok(format!("{id}\n"))
        }
    }
}

/// 引数か標準入力の本文。空なら断る
fn read_text(text: Option<String>) -> Result<String, String> {
    let content = match text {
        Some(text) => text,
        None => read_stdin()?,
    };
    if content.trim().is_empty() {
        return Err("the note text is empty".into());
    }
    Ok(content)
}

fn read_stdin() -> Result<String, String> {
    let mut stdin = io::stdin();
    if stdin.is_terminal() {
        eprintln!("Reading the note text from stdin (finish with Ctrl-D)");
    }
    let mut text = String::new();
    stdin
        .read_to_string(&mut text)
        .map_err(|e| format!("failed to read stdin: {e}"))?;
    Ok(text.trim_end_matches(['\n', '\r']).to_string())
}

fn read_notes(dir: &Path) -> Result<Vec<Note>, String> {
    match load_notes(dir) {
        Loaded::Missing => Ok(Vec::new()),
        Loaded::Ok(notes) => Ok(notes),
        Loaded::Unreadable(e) => Err(format!("failed to read notes.json: {e}")),
    }
}

fn to_json<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, String> {
    serde_json::to_string_pretty(value)
        .map(|json| json + "\n")
        .map_err(|e| e.to_string())
}

/// 1 行 1 件で「id・色・本文の最初の行」をタブ区切りにする
pub(crate) fn format_list(notes: &[Note]) -> String {
    let mut out = String::new();
    for note in notes {
        let _ = writeln!(out, "{}\t{}\t{}", note.id, note.color, summary(note));
    }
    out
}

fn summary(note: &Note) -> String {
    let line = note
        .content
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .replace('\t', " ");
    if line.chars().count() <= SUMMARY_MAX_CHARS {
        return line;
    }
    let mut short: String = line.chars().take(SUMMARY_MAX_CHARS).collect();
    short.push('…');
    short
}

pub(crate) fn find_note<'a>(notes: &'a [Note], id: &str) -> Result<&'a Note, String> {
    if let Some(note) = notes.iter().find(|n| n.id == id) {
        return Ok(note);
    }
    let mut matches = notes.iter().filter(|n| n.id.starts_with(id));
    match (matches.next(), matches.next()) {
        (Some(note), None) => Ok(note),
        (Some(_), Some(_)) => Err(format!("more than one note id starts with {id}")),
        _ => Err(format!("note not found: {id}")),
    }
}

/// 付箋の変更をアプリに頼み、保存されるまで待つ。
///
/// CLI が notes.json を直接書き換えると、起動中のアプリが次の保存で上書きして消してしまう。
/// 書き込みは必ずアプリに任せ、CLI は受け箱に依頼を置いてアプリに知らせるだけにする。
fn ask_app(dir: &Path, request: &Request) -> Result<(), String> {
    // 同時に呼ばれた CLI は 1 つずつ進める。アプリが止まっているときに 2 つ同時に
    // 起動すると、両方がアプリとして立ち上がり notes.json を上書きし合うことがある
    let lock = File::create(dir.join("cli.lock")).map_err(|e| format!("cli.lock: {e}"))?;
    lock.lock().map_err(|e| format!("cli.lock: {e}"))?;

    let path = inbox::submit(dir, request)?;
    let result = notify_app().and_then(|()| wait_for_app(&path, APP_TIMEOUT));
    if result.is_err() && !inbox::cancel(&path) {
        // 取り消せないのは、アプリが受け取ったあと。結果が出るのを待つ
        return wait_for_app(&path, APP_TIMEOUT);
    }
    result
}

fn wait_for_app(path: &Path, timeout: Duration) -> Result<(), String> {
    let start = Instant::now();
    loop {
        match inbox::outcome(path) {
            Outcome::Saved => return Ok(()),
            Outcome::Failed => {
                return Err("the app could not save the change (see the app's log)".into())
            }
            Outcome::Waiting if start.elapsed() >= timeout => {
                return Err("the app did not respond. \
                     If you just updated Hattotto, quit and reopen it, then try again"
                    .into())
            }
            Outcome::Waiting => std::thread::sleep(APP_POLL_INTERVAL),
        }
    }
}

/// アプリをもう 1 つ起動して受け箱を見させる。起動中のアプリがあれば、2 つ目は
/// 単一インスタンスの仕組みで引数を渡して終わる。無ければそのままアプリになる。
fn notify_app() -> Result<(), String> {
    // Homebrew が張るシンボリックリンク越しに呼ばれても .app を見つけられるようにする
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("failed to find the app: {e}"))?;
    let failed = |e: io::Error| format!("failed to start the app: {e}");
    match app_bundle(&exe) {
        // ターミナルの子にしないよう open に起動させる。-g は今の作業の前面を奪わないため
        Some(bundle) => {
            let status = Process::new("/usr/bin/open")
                .args(["-n", "-g"])
                .arg(bundle)
                .args(["--args", PROCESS_INBOX_ARG])
                .status()
                .map_err(failed)?;
            if !status.success() {
                return Err(format!(
                    "failed to start the app: open exited with {status}"
                ));
            }
        }
        None => {
            Process::new(&exe)
                .arg(PROCESS_INBOX_ARG)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(failed)?;
        }
    }
    Ok(())
}

/// `X.app/Contents/MacOS/hattotto` から `X.app` を返す。バンドルの外なら `None`。
pub(crate) fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let bundle = exe.ancestors().nth(3)?;
    (bundle.extension()? == "app" && exe.parent()?.ends_with("Contents/MacOS"))
        .then(|| bundle.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn note(id: &str, content: &str) -> Note {
        let mut n = Note::new("yellow");
        n.id = id.into();
        n.content = content.into();
        n
    }

    #[test]
    fn app_launches_are_not_commands() {
        for list in [&[][..], &["--from-autostart"], &[PROCESS_INBOX_ARG]] {
            assert_eq!(parse(&args(list)), Ok(None), "{list:?}");
        }
    }

    #[test]
    fn unknown_command_is_an_error() {
        assert!(parse(&args(&["lst"])).is_err());
        assert!(parse(&args(&["--list"])).is_err());
    }

    #[test]
    fn parses_list_and_show() {
        assert_eq!(
            parse(&args(&["list", "--json"])),
            Ok(Some(Command::List { json: true }))
        );
        assert_eq!(
            parse(&args(&["show", "abc"])),
            Ok(Some(Command::Show {
                id: "abc".into(),
                json: false
            }))
        );
        assert!(parse(&args(&["show"])).is_err());
        // 空の id は、付箋が 1 枚だけのとき前方一致で当たってしまう
        assert!(parse(&args(&["show", ""])).is_err());
        assert!(parse(&args(&["list", "extra"])).is_err());
    }

    #[test]
    fn parses_add() {
        let add = |text: Option<&str>, color: Option<&str>| {
            Ok(Some(Command::Add {
                text: text.map(Into::into),
                color: color.map(Into::into),
            }))
        };
        assert_eq!(parse(&args(&["add", "hi"])), add(Some("hi"), None));
        assert_eq!(
            parse(&args(&["add", "--color", "blue", "hi"])),
            add(Some("hi"), Some("blue"))
        );
        assert_eq!(parse(&args(&["add"])), add(None, None));
        assert_eq!(parse(&args(&["add", "-"])), add(None, None));
        assert_eq!(parse(&args(&["add", "- milk"])), add(Some("- milk"), None));
        assert_eq!(parse(&args(&["add", "--", "-x"])), add(Some("-x"), None));
    }

    #[test]
    fn parses_edit() {
        let edit = |text: Option<&str>| {
            Ok(Some(Command::Edit {
                id: "abc".into(),
                text: text.map(Into::into),
            }))
        };
        assert_eq!(parse(&args(&["edit", "abc", "- hi"])), edit(Some("- hi")));
        assert_eq!(parse(&args(&["edit", "abc", "-"])), edit(None));
        assert_eq!(parse(&args(&["edit", "abc"])), edit(None));
        assert_eq!(parse(&args(&["edit", "abc", "--", "-x"])), edit(Some("-x")));
    }

    #[test]
    fn parses_check_and_delete() {
        let check = |target, checked| {
            Ok(Some(Command::Check {
                id: "abc".into(),
                target,
                checked,
            }))
        };
        assert_eq!(
            parse(&args(&["check", "abc", "milk"])),
            check(CheckTarget::Text("milk".into()), true)
        );
        assert_eq!(
            parse(&args(&["uncheck", "abc", "--line", "3"])),
            check(CheckTarget::Line(3), false)
        );
        assert_eq!(
            parse(&args(&["delete", "abc"])),
            Ok(Some(Command::Delete { id: "abc".into() }))
        );
    }

    #[test]
    fn rejects_bad_edit_arguments() {
        for list in [
            &["edit"][..],
            &["edit", ""],
            &["edit", "", "text"],
            &["edit", "abc", "two", "words"],
            &["check", "abc"],
            &["check", "abc", " "],
            &["check", "", "milk"],
            &["check", "abc", "--line", "x"],
            &["check", "abc", "milk", "--line", "1"],
            &["delete"],
            &["delete", ""],
            &["delete", "-"],
            &["delete", "a", "b"],
        ] {
            assert!(parse(&args(list)).is_err(), "{list:?}");
        }
    }

    #[test]
    fn rejects_bad_add_arguments() {
        for list in [
            &["add", "--color", "red", "hi"][..],
            &["add", "--color"],
            &["add", "--colour", "hi"],
            &["add", "two", "words"],
        ] {
            assert!(parse(&args(list)).is_err(), "{list:?}");
        }
    }

    #[test]
    fn list_shows_first_non_empty_line() {
        let long = "あ".repeat(SUMMARY_MAX_CHARS + 1);
        let notes = [note("a", "\n\n# Title\nbody"), note("b", &long)];
        assert_eq!(
            format_list(&notes),
            format!(
                "a\tyellow\t# Title\nb\tyellow\t{}…\n",
                "あ".repeat(SUMMARY_MAX_CHARS)
            )
        );
    }

    #[test]
    fn finds_note_by_id_or_unique_prefix() {
        let notes = [note("abc1", "1"), note("abc2", "2"), note("abc", "3")];
        assert_eq!(find_note(&notes, "abc1").unwrap().content, "1");
        // 完全一致は、ほかの id の前方に当たっていても優先する
        assert_eq!(find_note(&notes, "abc").unwrap().content, "3");
        assert!(find_note(&notes, "ab").is_err());
        assert!(find_note(&notes, "x").is_err());
    }

    #[test]
    fn detects_app_bundle() {
        assert_eq!(
            app_bundle(Path::new(
                "/Applications/Hattotto.app/Contents/MacOS/hattotto"
            )),
            Some(PathBuf::from("/Applications/Hattotto.app"))
        );
        assert_eq!(app_bundle(Path::new("/repo/target/debug/hattotto")), None);
    }

    #[test]
    fn waiting_ends_when_the_request_is_saved_or_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let request = Request::Add(NoteRequest::new("x".into(), None));
        let path = inbox::submit(dir.path(), &request).unwrap();
        assert!(wait_for_app(&path, Duration::ZERO).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(wait_for_app(&path, Duration::ZERO).is_ok());
    }
}

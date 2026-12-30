//! 常駐側から見た設定画面。同じ実行ファイルを `--settings` で起動する別プロセスで、閉じれば終わる（PLAN §4.1）。
//!
//! 1 行 1 個の言葉でやり取りする。
//! 画面 → 常駐: `reload`（設定ファイルを書いた）、`suspend`・`resume`（ショートカットを一時的に外す・戻す）、`prepare`（モデルの取得）
//! 常駐 → 画面: `front`（前面に出す）、`changed`（設定が変わった）、`prepared <理由>`（取得が終わった。空なら成功）
use crate::{controller, ui};
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Mutex, PoisonError};

static WINDOW: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// 画面へ送る。開いていなければ何もしない。
pub fn send(line: &str) -> bool {
    let mut window = WINDOW.lock().unwrap_or_else(PoisonError::into_inner);
    window.as_mut().is_some_and(|w| writeln!(w, "{line}").is_ok())
}

/// 設定画面を開く。開いていれば前面に出す。
pub fn open() {
    if send("front") {
        return;
    }
    let Ok(program) = std::env::current_exe() else { return };
    let child = Command::new(program).arg("--settings").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let Ok(mut child) = child else { return };
    *WINDOW.lock().unwrap_or_else(PoisonError::into_inner) = child.stdin.take();
    std::thread::spawn(move || {
        for line in child.stdout.take().into_iter().flat_map(|s| BufReader::new(s).lines()).map_while(Result::ok) {
            if line == "prepare" {
                controller::prepare();
            } else {
                dispatch2::DispatchQueue::main().exec_async(move || ui::on_settings(&line));
            }
        }
        *WINDOW.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let _ = child.wait();
        // ショートカットを外したまま終わっていても戻す
        dispatch2::DispatchQueue::main().exec_async(|| ui::on_settings("resume"));
    });
}

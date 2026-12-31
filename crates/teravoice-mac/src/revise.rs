//! 入れた文章を、整えた文章に直す。違う所だけを後ろから順に直すので、直っていく様子が見える。
//!
//! 利用者の文章を消さないため、カーソルが入れた文章の末尾にあると言えるときだけ始め、利用者が何かしたら止める。
use crate::caret::{self, Before};
use crate::insert::Editor;
use std::time::Duration;
use teravoice_core::revise::{Step, plan};

/// キーを送り続ける時間のめやす。長い文章でも、これを大きく超えない。
const MOVING: Duration = Duration::from_millis(700);
/// 直した所を目で追えるように、1 か所ごとに置く間の合計の上限。
const PAUSES: Duration = Duration::from_millis(900);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 直した。`checked` は、始める前にカーソルの前の文字を読んで確かめられたか。
    Done { checked: bool },
    /// 利用者がキーを打った・クリックした。途中まで直っていることがある。
    Touched,
    /// カーソルの前の文字が、入れた文章と違う。または、選ばれているのが入力欄ではない。何もしていない。
    Mismatch,
}

/// `write` は文字を入れて、アプリが受け取るまで待つ。`untouched` は、利用者が何もしていなければ true。
pub fn revise(
    pid: i32,
    from: &str,
    to: &str,
    mut write: impl FnMut(&str),
    untouched: impl Fn() -> bool,
) -> Outcome {
    if !untouched() {
        return Outcome::Touched;
    }
    let Some(checked) = matches(pid, from) else { return Outcome::Mismatch };
    let steps = plan(from, to);
    let keys: usize = steps.iter().map(|s| if let Step::Left(n) | Step::Right(n) | Step::Delete(n) = s { *n } else { 0 }).sum();
    let changes = steps.iter().filter(|s| matches!(s, Step::Left(_))).count() as u32 + 1;
    let between = (MOVING / keys.max(1) as u32).min(Duration::from_millis(8));
    let pause = (PAUSES / changes).min(Duration::from_millis(120));
    let editor = Editor::default();
    let press = |n: usize, key: &dyn Fn()| {
        (0..n).all(|_| {
            let go = untouched();
            if go {
                key();
                std::thread::sleep(between);
            }
            go
        })
    };
    for step in steps {
        let go = match step {
            Step::Left(n) => {
                std::thread::sleep(pause);
                press(n, &|| editor.left())
            }
            Step::Right(n) => press(n, &|| editor.right()),
            Step::Delete(n) => press(n, &|| editor.delete()),
            Step::Type(text) => {
                let go = untouched();
                if go {
                    write(&text);
                }
                go
            }
        };
        if !go {
            return Outcome::Touched;
        }
    }
    Outcome::Done { checked }
}

/// カーソルの前が `text` か。違えば None、何が選ばれているかを答えないアプリでは Some(false)。
fn matches(pid: i32, text: &str) -> Option<bool> {
    let length = text.encode_utf16().count();
    let mut unknown = false;
    for _ in 0..5 {
        match caret::text_before(pid, length) {
            Before::Text(before) if before == text => return Some(true),
            before => unknown = before == Before::Unknown,
        }
        std::thread::sleep(Duration::from_millis(80)); // まだ入り終わっていない・読めるようになっていないことがある
    }
    unknown.then_some(false)
}

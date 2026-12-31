//! 入れた文章を、整えた文章に直す手順。違う所だけを後ろから順に直し、最後にカーソルを末尾へ戻す。
use unicode_segmentation::UnicodeSegmentation;

/// カーソルは直す文章の末尾から始まる。数は、キーを押す回数（見た目の 1 文字ごと）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Left(usize),
    Right(usize),
    /// カーソルの前を消す。
    Delete(usize),
    Type(String),
}

/// 比べる表の大きさの上限。超えたら、違いの始まりから終わりまでをまとめて直す。
const MAX_TABLE: usize = 4_000_000;

/// `before` の範囲と、そこに入る `after` の範囲。
type Change = (std::ops::Range<usize>, std::ops::Range<usize>);

pub fn plan(before: &str, after: &str) -> Vec<Step> {
    let before: Vec<&str> = before.graphemes(true).collect();
    let after: Vec<&str> = after.graphemes(true).collect();
    let mut steps = Vec::new();
    let mut left = 0; // カーソルより後ろにある文字の数（直した後の数え方）
    let mut end = before.len(); // カーソルの、before での位置
    for (old, new) in changes(&before, &after).into_iter().rev() {
        let typed = match steps.last() {
            Some(Step::Type(text)) => text.graphemes(true).count(),
            _ => 0,
        };
        let back = typed + end - old.end;
        if back > 0 {
            steps.push(Step::Left(back));
            left += back;
        }
        if !old.is_empty() {
            steps.push(Step::Delete(old.len()));
        }
        if !new.is_empty() {
            steps.push(Step::Type(after[new].concat()));
        }
        end = old.start;
    }
    if left > 0 {
        steps.push(Step::Right(left));
    }
    steps
}

fn changes(before: &[&str], after: &[&str]) -> Vec<Change> {
    let head = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let tail = before[head..].iter().rev().zip(after[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&before[head..before.len() - tail], &after[head..after.len() - tail]);
    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    if (a.len() + 1) * (b.len() + 1) > MAX_TABLE {
        return vec![(head..head + a.len(), head..head + b.len())];
    }
    // 最長共通部分列。common[i][j] は a[i..] と b[j..] の共通の長さ
    let width = b.len() + 1;
    let mut common = vec![0_u16; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i * width + j] = if a[i] == b[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let mut changes: Vec<Change> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let (from_i, from_j) = (i, j);
        while (i < a.len() || j < b.len()) && !(i < a.len() && j < b.len() && a[i] == b[j]) {
            if j == b.len() || (i < a.len() && common[(i + 1) * width + j] >= common[i * width + j + 1]) {
                i += 1;
            } else {
                j += 1;
            }
        }
        match changes.last_mut() {
            // 1 文字だけ残して両側を直すと、ちらついて読みにくいので 1 回にまとめる
            Some((old, new)) if from_i + head <= old.end + 1 => (old.end, new.end) = (i + head, j + head),
            _ => changes.push((from_i + head..i + head, from_j + head..j + head)),
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 手順どおりにキーを押した結果。
    fn press(before: &str, steps: &[Step]) -> (String, bool) {
        let mut text: Vec<String> = before.graphemes(true).map(Into::into).collect();
        let mut caret = text.len();
        for step in steps {
            match step {
                Step::Left(n) => caret -= n,
                Step::Right(n) => caret += n,
                Step::Delete(n) => {
                    text.drain(caret - n..caret);
                    caret -= n;
                }
                Step::Type(new) => {
                    for (i, c) in new.graphemes(true).enumerate() {
                        text.insert(caret + i, c.into());
                    }
                    caret += new.graphemes(true).count();
                }
            }
        }
        (text.concat(), caret == text.len())
    }

    #[test]
    fn only_the_differences_are_touched() {
        let steps = plan("えーと来週の火曜日に大阪へ出頭するので", "来週の火曜日に大阪へ出張するので、");
        assert_eq!(
            steps,
            [
                Step::Type("、".into()),
                Step::Left(5),
                Step::Delete(1),
                Step::Type("張".into()),
                Step::Left(12),
                Step::Delete(3),
                Step::Right(17),
            ]
        );
    }

    #[test]
    fn the_result_is_always_the_new_text_with_the_caret_at_its_end() {
        let texts = [
            "",
            "はい。",
            "えーと来週の火曜日に大阪へ出頭するので新幹線の切符を予約しておいてもらえますか",
            "来週の火曜日に、大阪へ出張するので、新幹線の切符を予約しておいてもらえますか？",
            "open the reposi tory now",
            "Open the repository now.",
            "家族👨‍👩‍👧と🇯🇵が\u{304b}\u{3099}です",
            "家族と🇯🇵👍🏽がです",
        ];
        for before in texts {
            for after in texts {
                let steps = plan(before, after);
                assert_eq!(press(before, &steps), (after.into(), true), "{before} → {after}: {steps:?}");
                assert_eq!(before == after, steps.is_empty());
            }
        }
    }

    #[test]
    fn a_very_long_text_is_changed_in_one_piece() {
        let (before, after) = ("あい".repeat(3000), "うい".repeat(3000));
        assert_eq!(press(&before, &plan(&before, &after)), (after, true));
    }
}

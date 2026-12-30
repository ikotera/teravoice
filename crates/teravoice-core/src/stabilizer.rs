//! 途中の認識結果から「もう変わらない」とみなせる先頭部分だけを取り出す。
//!
//! 録音の先頭から何度も認識し直し、続けて 2 回一致した先頭部分を確定にする（LocalAgreement）。考え方は
//! speech.cpp の `agreed_beginning`（MIT）と同じ。日本語は単語の区切りが無いので、最新の結果の末尾の
//! 数文字は一致していても確定しない。確定した文字は後から変えない。後の認識が確定済みの部分と
//! 食い違ったときは、文字の並びを突き合わせて「続き」の位置を探し、そこから後ろだけを足す。

/// 最新の結果の末尾で、確定させない文字数（Kanaria で決めた値）。
const HOLD: usize = 3;
/// 同じ結果がこの回数だけ続いたら（話が途切れたら）、末尾まで確定する。
const STILL: u32 = 3;

#[derive(Debug)]
pub struct Stabilizer {
    hold: usize,
    committed: Vec<char>,
    previous: Vec<char>,
    unchanged: u32,
}

impl Default for Stabilizer {
    fn default() -> Self {
        Self::with_hold(HOLD)
    }
}

impl Stabilizer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 末尾の `hold` 文字を確定させない。途中結果があまり変わらないエンジンでは小さくする。
    pub fn with_hold(hold: usize) -> Self {
        Self { hold, committed: Vec::new(), previous: Vec::new(), unchanged: 0 }
    }

    /// いまの区間で確定した文字。
    pub fn committed(&self) -> String {
        self.committed.iter().collect()
    }

    /// 途中の認識結果を受け取り、新しく確定した続きを返す。
    pub fn update(&mut self, reading: &str) -> String {
        let reading: Vec<char> = reading.trim().chars().collect();
        if !reading.is_empty() && reading == self.previous {
            self.unchanged += 1;
        } else {
            self.unchanged = 0;
        }
        let mut end = if self.unchanged >= STILL {
            reading.len()
        } else {
            let agreed = self.previous.iter().zip(&reading).take_while(|(a, b)| a == b).count();
            back_to_word_start(&reading, agreed.min(reading.len().saturating_sub(self.hold)))
        };
        // 文末の句読点は、話の切れ目に付いて後で消えることが多いので、続きが来るまで待つ
        while end > 0 && is_mark(reading[end - 1]) {
            end -= 1;
        }
        let added = match continuation(&self.committed, &reading) {
            Some(start) if start < end => reading[start..end].to_vec(),
            _ => Vec::new(),
        };
        self.previous = reading;
        self.committed.extend(&added);
        added.into_iter().collect()
    }

    /// もう変わらないと分かっている続きを受け取る（増えた分だけが届くエンジン、別の所で確定した文字）。
    pub fn accept(&mut self, text: &str) {
        self.committed.extend(text.chars());
    }

    /// 話し終わった後の認識結果を受け取り、まだ確定していない残りを返す。
    pub fn finish(&mut self, reading: &str) -> String {
        let reading: Vec<char> = reading.trim().chars().collect();
        let start = align(&self.committed, &reading).0;
        let added = reading[start..].to_vec();
        self.committed.extend(&added);
        self.previous.clear();
        self.unchanged = 0;
        added.into_iter().collect()
    }

    /// 長い録音を区切る。`reading` は区切りより前の音声の最終結果。まだ確定していない残りを返し、
    /// 区切りより後ろの分まで確定していたときは、その分を次の区間の確定済みとして引き継ぐ。
    pub fn split(&mut self, reading: &str) -> String {
        let first: Vec<char> = reading.trim().chars().collect();
        if spoken(&first).len() >= spoken(&self.committed).len() {
            let added = self.finish(reading);
            self.committed.clear();
            return added;
        }
        let end = align(&first, &self.committed).0;
        self.committed.drain(..end);
        self.previous.clear();
        self.unchanged = 0;
        String::new()
    }
}

/// 2 つの区間の文字をつなぐときの間。英単語どうしのときだけ空白を入れる。
pub fn separator(before: &str, after: &str) -> &'static str {
    match (before.chars().next_back(), after.chars().next()) {
        (Some(a), Some(b)) if (in_word(a) || matches!(a, '.' | ',' | '?' | '!')) && in_word(b) => " ",
        _ => "",
    }
}

fn is_mark(c: char) -> bool {
    c.is_whitespace() || matches!(c, '、' | '。' | '，' | '．' | '！' | '？' | '…' | ',' | '.' | '!' | '?')
}

fn in_word(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// 英単語の途中なら、単語の先頭まで戻る。
fn back_to_word_start(reading: &[char], mut end: usize) -> usize {
    while end > 0 && end < reading.len() && in_word(reading[end - 1]) && in_word(reading[end]) {
        end -= 1;
    }
    end
}

/// 句読点と空白を除いた文字と、元の位置。
fn spoken(text: &[char]) -> Vec<(char, usize)> {
    text.iter()
        .enumerate()
        .filter(|(_, c)| !is_mark(**c))
        .map(|(i, c)| (c.to_ascii_lowercase(), i))
        .collect()
}

/// `committed` が `reading` の先頭に当たるとみて、続きが始まる位置を返す。食い違いが大きければ None
/// （その回は何も足さず、次の結果か最終結果を待つ）。
fn continuation(committed: &[char], reading: &[char]) -> Option<usize> {
    let (start, cost) = align(committed, reading);
    (cost <= (committed.len() / 5).max(2)).then_some(start)
}

/// `head` に最も近い `reading` の先頭部分の終わりの位置と、違いの数（編集距離）。句読点は比べない。
fn align(head: &[char], reading: &[char]) -> (usize, usize) {
    let (a, b) = (spoken(head), spoken(reading));
    if a.is_empty() {
        return (0, 0);
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, (x, _)) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, (y, _)) in b.iter().enumerate() {
            let substituted = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = substituted.min(row[j] + 1).min(diagonal + 1);
        }
    }
    // 同じ近さなら後ろを選ぶ（「出発」と「出頭」のような置き換えを、欠落より優先する）
    let (count, cost) = row
        .iter()
        .enumerate()
        .rev()
        .min_by_key(|(_, cost)| **cost)
        .map_or((0, 0), |(count, cost)| (count, *cost));
    let mut end = if count == 0 { 0 } else { b[count - 1].1 + 1 };
    // 確定済みの末尾が句読点なら、同じ所の句読点をもう一度足さない
    if head.last().is_some_and(|c| is_mark(*c)) {
        while end < reading.len() && is_mark(reading[end]) {
            end += 1;
        }
    }
    (end, cost)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(readings: &[&str], last: &str) -> (Vec<String>, String) {
        let mut s = Stabilizer::new();
        let mut steps: Vec<String> = readings.iter().map(|r| s.update(r)).collect();
        steps.push(s.finish(last));
        let all = steps.concat();
        (steps, all)
    }

    #[test]
    fn commits_only_what_two_readings_agree_on() {
        let (steps, all) = run(
            &["本日", "本日は晴天なり盆", "本日は晴天なり温泉に", "本日は晴天なり音声認識の"],
            "本日は晴天なり音声認識のテスト。",
        );
        assert_eq!(steps, ["", "本日", "は晴天なり", "", "音声認識のテスト。"]);
        assert_eq!(all, "本日は晴天なり音声認識のテスト。");
    }

    #[test]
    fn a_pause_commits_the_tail_without_its_mark() {
        let r = "今日は寒いですね。";
        let (steps, all) = run(&[r, r, r, r, "今日は寒いですね午後から"], "今日は寒いですね。午後から雪です。");
        assert_eq!(steps[3], "すね");
        assert_eq!(all, "今日は寒いですね。午後から雪です。");
    }

    #[test]
    fn a_later_reading_never_changes_committed_text() {
        let (_, all) = run(
            &["大阪へ出発する予定", "大阪へ出発する予定です", "大阪へ出頭する予定ですので", "大阪へ出頭する予定ですので新幹線"],
            "大阪へ出頭する予定ですので新幹線で。",
        );
        assert_eq!(all, "大阪へ出発する予定ですので新幹線で。");
    }

    #[test]
    fn marks_that_come_and_go_are_not_doubled() {
        let mut s = Stabilizer::new();
        s.update("しています。明日の会議は");
        assert_eq!(s.update("しています。明日の会議は午後"), "しています。明日の会議");
        s.update("しています明日の会議は午後三時");
        assert_eq!(s.finish("しています明日の会議は午後三時です。"), "は午後三時です。");
    }

    #[test]
    fn english_words_are_not_cut() {
        let mut s = Stabilizer::new();
        s.update("open the repository");
        assert_eq!(s.update("open the repository now"), "open the repository");
        let mut s = Stabilizer::new();
        s.update("open the reposi");
        assert_eq!(s.update("open the repository"), "open the");
    }

    #[test]
    fn empty_and_shrinking_readings_add_nothing() {
        let mut s = Stabilizer::new();
        assert_eq!(s.update(""), "");
        s.update("テストをしています");
        s.update("テストをしています");
        assert_eq!(s.committed(), "テストをして");
        assert_eq!(s.update(""), "");
        assert_eq!(s.finish(""), "");
        assert_eq!(s.committed(), "テストをして");
    }

    #[test]
    fn split_adds_the_rest_or_carries_the_surplus() {
        let mut s = Stabilizer::new();
        s.update("今日は寒いですね");
        s.update("今日は寒いですね");
        assert_eq!(s.split("今日は寒いですね。"), "ですね。");
        assert_eq!(s.committed(), "");

        let mut s = Stabilizer::new();
        s.update("今日は寒いですね午後から雪が降る");
        s.update("今日は寒いですね午後から雪が降る");
        assert_eq!(s.committed(), "今日は寒いですね午後から雪");
        assert_eq!(s.split("今日は寒いですね。"), "");
        assert_eq!(s.committed(), "午後から雪");
        assert_eq!(s.finish("午後から雪が降ります。"), "が降ります。");
    }

    #[test]
    fn separator_is_only_for_words() {
        assert_eq!(separator("です。", "明日"), "");
        assert_eq!(separator("hello", "world"), " ");
        assert_eq!(separator("hello", "です"), "");
        assert_eq!(separator("", "a"), "");
    }

    /// Kanaria の実際の途中結果（合成音声）を流し、確定した文字が最終結果とほぼ同じになることを確かめる。
    #[test]
    fn real_readings_end_close_to_the_final_text() {
        let data = include_str!("../tests/data/kanaria-readings.txt");
        let mut cases = 0;
        for block in data.split("\n\n").filter(|b| !b.trim().is_empty()) {
            let lines: Vec<&str> = block.lines().filter(|l| !l.starts_with('#')).collect();
            let (last, partial) = lines.split_last().expect("1 行以上");
            let (steps, all) = run(partial, last);
            let (_, cost) = align(&all.chars().collect::<Vec<_>>(), &last.chars().collect::<Vec<_>>());
            let length = last.chars().count();
            assert!(cost * 20 <= length, "違い {cost}/{length}\n{all}\n{last}");
            let early: usize = steps[..steps.len() - 1].iter().map(|s| s.chars().count()).sum();
            assert!(length < 20 || early * 2 > length, "話している間に半分以上が出る: {early}/{length}");
            cases += 1;
        }
        assert!(cases >= 5);
    }
}

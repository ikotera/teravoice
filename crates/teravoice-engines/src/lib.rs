//! 認識エンジン。Kanaria（speech.cpp の子プロセス）と、挿入だけを確かめるための固定文。
mod kanaria;
mod test_text;
mod worker;

pub use kanaria::{Kanaria, NO_MODEL, Options};
pub use test_text::TestText;

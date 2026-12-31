//! teravoice の常駐アプリ。メニューバーに常駐し、ショートカットを押している間だけ録音して文字を入れる。
mod capture;
mod controller;
mod files;
mod settings;
mod settings_window;
mod ui;
mod writer;

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

/// 起動の指定。どれも動作の確認用で、普段は付けない。
#[derive(Default)]
struct Args {
    /// ショートカットを登録せず、許可も聞かず、モデルの準備もしない。
    check: bool,
    /// マイクの代わりにこの音声（16 kHz モノラル 16 ビットの生データ）を流し、文字は入れずに標準出力に出す。
    play: Option<PathBuf>,
    /// この秒数で終わる。
    exit_after: Option<u64>,
}

fn main() {
    let mut args = Args::default();
    let mut words = std::env::args().skip(1);
    while let Some(word) = words.next() {
        match word.as_str() {
            "--version" => {
                println!("teravoice {}", teravoice_core::version_label());
                return;
            }
            "--settings" => return settings_window::run(None),
            // 確認用: 画面を出さずに各タブを PNG に書き、部品を操作して設定ファイルに届くことを確かめる
            "--settings-check" => return settings_window::run(words.next().map(Into::into)),
            "--open-settings" => dispatch2::DispatchQueue::main().exec_async(settings::open),
            "--check" => args.check = true,
            "--play" => {
                args.play = words.next().map(Into::into);
                args.check = true;
            }
            "--exit-after" => args.exit_after = words.next().and_then(|s| s.parse().ok()),
            other => {
                eprintln!("teravoice: unknown option {other}");
                std::process::exit(2);
            }
        }
    }
    if let Some(seconds) = args.exit_after {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            dispatch2::DispatchQueue::main().exec_async(ui::quit);
        });
    }
    let (config, error) = files::load_config();
    let (sender, receiver) = channel();
    controller::start(config.clone(), args.play, sender.clone(), receiver);
    ui::run(config, error, args.check, sender);
}

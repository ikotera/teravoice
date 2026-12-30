//! API キーの置き場所（ログインキーチェーン）。設定ファイル・ログには書かない。
use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

const SERVICE: &str = "com.ikotera.teravoice";

pub fn get(account: &str) -> Option<String> {
    let key = String::from_utf8(get_generic_password(SERVICE, account).ok()?).ok()?;
    (!key.is_empty()).then_some(key)
}

/// 保存する。空なら消す。
pub fn set(account: &str, key: &str) -> Result<(), String> {
    if key.is_empty() {
        let _ = delete_generic_password(SERVICE, account); // 無ければ何もしない
        return Ok(());
    }
    set_generic_password(SERVICE, account, key.as_bytes()).map_err(|e| e.to_string())
}

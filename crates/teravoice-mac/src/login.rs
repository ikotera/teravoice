//! ログイン時の起動（SMAppService。mouse-dict-ocr の login_item.rs を元にした）。`.app` の中からだけ使える。
use objc2_service_management::{SMAppService, SMAppServiceStatus};

pub fn is_enabled() -> bool {
    // SAFETY: 引数の無い公開 API。
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    // SAFETY: 公開 API。結果はエラーとして返る。
    let result = unsafe {
        let service = SMAppService::mainAppService();
        if enabled { service.registerAndReturnError() } else { service.unregisterAndReturnError() }
    };
    result.map_err(|e| e.localizedDescription().to_string())
}

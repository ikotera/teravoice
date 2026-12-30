//! 録音の間だけ、macOS にタイマーや処理を間引かれないようにする（App Nap の抑制）。
//! 窓の無い常駐アプリは裏のアプリとして扱われ、放っておくと短い待ちが数倍に延びる。
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

pub struct Activity(Retained<ProtocolObject<dyn NSObjectProtocol>>);

// SAFETY: 中身は不透明な印で、NSProcessInfo に返すだけ。NSProcessInfo はどのスレッドからも使える。
unsafe impl Send for Activity {}

impl Activity {
    pub fn begin() -> Self {
        let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep | NSActivityOptions::LatencyCritical;
        Self(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &NSString::from_str("Voice input")))
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        // SAFETY: begin が返した印を 1 回だけ返す。
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}

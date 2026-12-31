#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
#[path = "../src/updates.rs"]
mod updates;

fn main() {
    use objc2::{class, msg_send, runtime::AnyObject};
    unsafe {
        let _: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let controller = updates::start().expect("Sparkle controller");
        let updater: *mut AnyObject = msg_send![&*controller, updater];
        let ready: bool = msg_send![updater, canCheckForUpdates];
        assert!(ready);
    }
    let _ = updates::check as fn(&AnyObject);
}

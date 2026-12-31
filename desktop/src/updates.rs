use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
};

pub fn start() -> Option<Retained<AnyObject>> {
    use objc2_foundation::{NSBundle, NSString};
    let app = NSBundle::mainBundle();
    app.objectForInfoDictionaryKey(&NSString::from_str("SUPublicEDKey"))?;
    app.objectForInfoDictionaryKey(&NSString::from_str("SUFeedURL"))?;
    let path = NSString::from_str(&format!(
        "{}/Sparkle.framework",
        app.privateFrameworksPath()?
    ));
    let framework = NSBundle::bundleWithPath(&path)?;
    // Called on GPUI's main thread. Only load the framework inside the signed app.
    unsafe {
        if !framework.load() {
            return None;
        }
        let class = AnyClass::get(c"SPUStandardUpdaterController")?;
        let instance: Allocated<AnyObject> = msg_send![class, alloc];
        let nil = std::ptr::null_mut::<AnyObject>();
        msg_send![instance, initWithStartingUpdater: true, updaterDelegate: nil, userDriverDelegate: nil]
    }
}

pub fn check(controller: &AnyObject) {
    unsafe {
        let _: () = msg_send![controller, checkForUpdates: std::ptr::null_mut::<AnyObject>()];
    }
}

//! Desktop notifications: the UserNotifications framework on macOS, `notify-send` on
//! Linux, toasts on Windows.
//!
//! On macOS permission is requested the first time a notification is needed. A click on a
//! notification calls the handler installed with `init` with the card id. The framework
//! only works from inside an app bundle (Muster.app); a bare binary has no bundle
//! identifier, so there `status()` reports `Unavailable` and nothing is posted.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Not running from an app bundle.
    Unavailable,
    /// Permission not asked yet (asked on first need).
    Unknown,
    Requesting,
    Granted,
    Denied,
}

static STATUS: AtomicU8 = AtomicU8::new(0);
static ON_CLICK: OnceLock<Box<dyn Fn(String) + Send + Sync>> = OnceLock::new();

fn set(s: Status) {
    STATUS.store(s as u8 + 1, Ordering::SeqCst);
}

pub fn status() -> Status {
    match STATUS.load(Ordering::SeqCst) {
        1 => Status::Unavailable,
        2 => Status::Unknown,
        3 => Status::Requesting,
        4 => Status::Granted,
        5 => Status::Denied,
        _ => Status::Unavailable,
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AllocAnyThread};
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions,
        UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
        UNUserNotificationCenterDelegate,
    };

    define_class!(
        // SAFETY: NSObject has no subclassing requirements; no ivars, no Drop.
        #[unsafe(super(NSObject))]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                completion: &block2::DynBlock<dyn Fn()>,
            ) {
                let id = response.notification().request().identifier().to_string();
                if let Some(card) = id.strip_prefix("card:").and_then(|r| r.split(':').next()) {
                    if let Some(f) = ON_CLICK.get() {
                        f(card.to_string());
                    }
                }
                completion.call(());
            }

            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                // Shown even when Muster is the active app (e.g. its window is hidden).
                completion.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }
        }
    );

    fn in_bundle() -> bool {
        NSBundle::mainBundle().bundleIdentifier().is_some()
    }

    /// Installs the delegate. Call once, on the main thread.
    pub fn init(on_click: impl Fn(String) + Send + Sync + 'static) {
        let _ = ON_CLICK.set(Box::new(on_click));
        if !in_bundle() {
            set(Status::Unavailable);
            return;
        }
        set(Status::Unknown);
        let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
        let center = UNUserNotificationCenter::currentNotificationCenter();
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The center holds its delegate weakly; keep ours for the life of the app.
        std::mem::forget(delegate);
    }

    fn deliver(title: &str, subtitle: &str, body: &str, card_id: &str) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        if !subtitle.is_empty() {
            content.setSubtitle(&NSString::from_str(subtitle));
        }
        content.setBody(&NSString::from_str(body));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        content.setThreadIdentifier(&NSString::from_str(card_id));
        let ident = format!(
            "card:{card_id}:{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
        );
        let req =
            UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&ident), &content, None);
        let done = RcBlock::new(|err: *mut NSError| {
            if !err.is_null() {
                eprintln!("muster: notification not delivered: {}", unsafe { &*err }.localizedDescription());
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&req, Some(&done));
    }

    /// Posts a notification, asking for permission first if it has not been asked yet.
    pub fn post(title: String, subtitle: String, body: String, card_id: String) {
        match status() {
            Status::Granted => deliver(&title, &subtitle, &body, &card_id),
            Status::Unknown => {
                set(Status::Requesting);
                let block = RcBlock::new(move |granted: Bool, err: *mut NSError| {
                    if granted.as_bool() {
                        set(Status::Granted);
                        deliver(&title, &subtitle, &body, &card_id);
                    } else {
                        set(Status::Denied);
                        if !err.is_null() {
                            eprintln!(
                                "muster: notification permission error: {}",
                                unsafe { &*err }.localizedDescription()
                            );
                        }
                    }
                });
                UNUserNotificationCenter::currentNotificationCenter()
                    .requestAuthorizationWithOptions_completionHandler(
                        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge,
                        &block,
                    );
            }
            // Requesting: drop this one; Denied/Unavailable: nothing to do.
            _ => {}
        }
    }
}

#[cfg(target_os = "macos")]
pub use imp::{init, post};

#[cfg(target_os = "linux")]
pub use linux::{init, post};

/// Through `notify-send` (libnotify-bin), which needs no library in the app.
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::process::{Command, Stdio};

    pub fn init(on_click: impl Fn(String) + Send + Sync + 'static) {
        let _ = ON_CLICK.set(Box::new(on_click));
        let found = Command::new("notify-send").arg("--version").stdout(Stdio::null()).status();
        set(if found.is_ok_and(|s| s.success()) { Status::Granted } else { Status::Unavailable });
    }

    /// The body is read as markup by most notification servers.
    fn escape(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }

    pub fn post(title: String, subtitle: String, body: String, card_id: String) {
        if status() != Status::Granted {
            return;
        }
        let text = [subtitle, body].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        // `--wait` keeps the process until the notification goes, and prints the action
        // taken, so each one waits on a thread of its own.
        std::thread::spawn(move || {
            let out = Command::new("notify-send")
                .args(["--app-name=Muster", "--icon=muster-app", "--wait", "--action=default=Open", "--"])
                .args([title, escape(&text)])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output();
            if out.is_ok_and(|o| o.stdout.starts_with(b"default")) {
                if let Some(f) = ON_CLICK.get() {
                    f(card_id);
                }
            }
        });
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn markup_is_escaped() {
            assert_eq!(super::escape("a < b && <i>"), "a &lt; b &amp;&amp; &lt;i&gt;");
        }
    }
}

#[cfg(windows)]
pub use windows::{init, post};

#[cfg(windows)]
mod windows {
    use super::*;
    use tauri_winrt_notification::Toast;

    pub fn init(on_click: impl Fn(String) + Send + Sync + 'static) {
        let _ = ON_CLICK.set(Box::new(on_click));
        set(Status::Granted);
    }

    /// Windows shows toasts only for an app whose shortcut carries its id, which the
    /// installer makes. A development build borrows PowerShell's.
    fn app_id() -> &'static str {
        let dev = std::env::current_exe().is_ok_and(|p| p.components().any(|c| c.as_os_str() == "target"));
        if dev {
            Toast::POWERSHELL_APP_ID
        } else {
            "dev.muster.desktop"
        }
    }

    pub fn post(title: String, subtitle: String, body: String, card_id: String) {
        let mut toast = Toast::new(app_id()).title(&title);
        if !subtitle.is_empty() {
            toast = toast.text1(&subtitle);
        }
        if !body.is_empty() {
            toast = toast.text2(&body);
        }
        let shown = toast
            .on_activated(move |_| {
                if let Some(f) = ON_CLICK.get() {
                    f(card_id.clone());
                }
                Ok(())
            })
            .show();
        if let Err(e) = shown {
            eprintln!("muster: notification not delivered: {e}");
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn init(_on_click: impl Fn(String) + Send + Sync + 'static) {
    set(Status::Unavailable);
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn post(_title: String, _subtitle: String, _body: String, _card_id: String) {}

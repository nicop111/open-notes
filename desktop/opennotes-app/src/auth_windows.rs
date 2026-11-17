//! "Confirm it's you" on Windows – the same API as `auth.rs` on Linux (decision 0011):
//!
//! - Password: the Windows account's password, checked with `LogonUserW` (blocks; call it on a
//!   worker thread).
//! - Fingerprint: Windows Hello (`UserConsentVerifier`) – face, fingerprint or PIN in the system
//!   prompt. [`start_fingerprint`] reports `Ready` while the prompt is up, `Matched` when it
//!   confirms, and `Unavailable` without Windows Hello or when the prompt is cancelled, so the
//!   dialog falls back to the password.

use std::thread;

use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW};
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{HSTRING, PCWSTR, factory};

/// The logged-in user's name (the account the password belongs to).
pub fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

/// True if `password` is the logged-in user's Windows password.
pub fn check_password(password: &str) -> bool {
    let user = HSTRING::from(user_name());
    let password = HSTRING::from(password);
    // The local account first, then the account's domain (Microsoft or domain accounts).
    let domains = [Some(".".to_owned()), std::env::var("USERDOMAIN").ok()];
    domains.into_iter().flatten().any(|domain| {
        let domain = HSTRING::from(domain);
        let mut token = HANDLE::default();
        let ok = unsafe {
            LogonUserW(
                PCWSTR(user.as_ptr()),
                PCWSTR(domain.as_ptr()),
                PCWSTR(password.as_ptr()),
                LOGON32_LOGON_INTERACTIVE,
                LOGON32_PROVIDER_DEFAULT,
                &mut token,
            )
        }
        .is_ok();
        if ok {
            unsafe {
                let _ = CloseHandle(token);
            }
        }
        ok
    })
}

/// What Windows Hello reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FingerEvent {
    /// The Windows Hello prompt is shown.
    Ready,
    /// Not used on Windows (the system prompt handles retries itself).
    NoMatch,
    Matched,
    /// No Windows Hello, the prompt was cancelled, or an error: use the password.
    Unavailable,
}

/// A running Windows Hello check. The system prompt can't be withdrawn; its answer is ignored
/// once this is dropped.
pub struct FingerprintCheck {
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for FingerprintCheck {
    fn drop(&mut self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Starts Windows Hello for the window in front. `on_event` runs on a worker thread; the last
/// event is `Matched` or `Unavailable` (none after the check was dropped).
pub fn start_fingerprint(on_event: impl Fn(FingerEvent) + Send + 'static) -> FingerprintCheck {
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = cancelled.clone();
    // The window handle is taken now, while the app's window is in front.
    let window = unsafe { GetForegroundWindow() }.0 as isize;
    thread::spawn(move || {
        let event = match verify(window, &|| {
            if !flag.load(std::sync::atomic::Ordering::SeqCst) {
                on_event(FingerEvent::Ready)
            }
        }) {
            Ok(true) => FingerEvent::Matched,
            Ok(false) => FingerEvent::Unavailable,
            Err(e) => {
                log::info!("Windows Hello unavailable: {e}");
                FingerEvent::Unavailable
            }
        };
        if !flag.load(std::sync::atomic::Ordering::SeqCst) {
            on_event(event);
        }
    });
    FingerprintCheck { cancelled }
}

fn verify(window: isize, ready: &dyn Fn()) -> windows::core::Result<bool> {
    let availability = UserConsentVerifier::CheckAvailabilityAsync()?.join()?;
    if availability != UserConsentVerifierAvailability::Available {
        return Ok(false);
    }
    ready();
    let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    let message = HSTRING::from("Open Notes: confirm it’s you");
    let window = windows::Win32::Foundation::HWND(window as *mut _);
    let operation: windows_future::IAsyncOperation<UserConsentVerificationResult> =
        unsafe { interop.RequestVerificationForWindowAsync(window, &message)? };
    Ok(operation.join()? == UserConsentVerificationResult::Verified)
}

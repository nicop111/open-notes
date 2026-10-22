//! "Confirm it's you" before sensitive sync actions (adding or removing a device, the admin
//! role, regenerating the passphrase), like the fingerprint / screen lock prompt on Android
//! (decision 0011).
//!
//! - Password: checked through PAM as the logged-in user, service `open-notes` (without its own
//!   file in `/etc/pam.d` PAM uses `other`, usually `common-auth`). [`check_password`] blocks
//!   (failed attempts are delayed by PAM): call it on a worker thread.
//! - Fingerprint: fprintd's D-Bus API on the system bus ([`start_fingerprint`]); unavailable
//!   without a reader or enrolled fingers.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::thread;

use futures_lite::StreamExt;

/// The logged-in user's name (the account the password belongs to).
pub fn user_name() -> String {
    unsafe {
        let pw = getpwuid(getuid());
        if !pw.is_null() && !(*pw).pw_name.is_null() {
            return CStr::from_ptr((*pw).pw_name).to_string_lossy().into_owned();
        }
    }
    std::env::var("USER").unwrap_or_default()
}

/// True if `password` is the logged-in user's password.
pub fn check_password(password: &str) -> bool {
    let (Ok(service), Ok(user), Ok(password)) = (
        CString::new("open-notes"),
        CString::new(user_name()),
        CString::new(password),
    ) else {
        return false;
    };
    let conv = PamConv {
        conv: converse,
        appdata_ptr: password.as_ptr() as *mut c_void,
    };
    unsafe {
        let mut handle = std::ptr::null_mut();
        if pam_start(service.as_ptr(), user.as_ptr(), &conv, &mut handle) != PAM_SUCCESS {
            return false;
        }
        let status = pam_authenticate(handle, 0);
        pam_end(handle, status);
        status == PAM_SUCCESS
    }
}

/// What the fingerprint reader reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FingerEvent {
    /// Waiting for a finger.
    Ready,
    /// A finger that does not match; it keeps waiting.
    NoMatch,
    Matched,
    /// No reader, no enrolled fingers or an error: use the password.
    Unavailable,
}

/// A running fingerprint check; dropping it stops the check and releases the reader.
pub struct FingerprintCheck {
    cancel: async_channel::Sender<()>,
}

impl Drop for FingerprintCheck {
    fn drop(&mut self) {
        let _ = self.cancel.try_send(());
    }
}

/// Starts matching any enrolled finger of the logged-in user. `on_event` runs on a worker
/// thread; the last event is `Matched` or `Unavailable` (none after a cancel).
pub fn start_fingerprint(on_event: impl Fn(FingerEvent) + Send + 'static) -> FingerprintCheck {
    let (cancel, cancelled) = async_channel::bounded(1);
    thread::spawn(move || {
        let outcome = zbus::block_on(futures_lite::future::or(
            async {
                let _ = cancelled.recv().await;
                Ok(None)
            },
            verify(&on_event),
        ));
        match outcome {
            Ok(Some(event)) => on_event(event),
            Ok(None) => {}
            Err(e) => {
                log::info!("fingerprint unavailable: {e}");
                on_event(FingerEvent::Unavailable);
            }
        }
    });
    FingerprintCheck { cancel }
}

const FPRINT: &str = "net.reactivated.Fprint";

/// Claims the default reader and verifies until a match (`Some(Matched)`) or a final error.
/// The reader is released again when this future ends or is dropped (connection closed).
async fn verify(on_event: &impl Fn(FingerEvent)) -> zbus::Result<Option<FingerEvent>> {
    let conn = zbus::Connection::system().await?;
    let manager = zbus::Proxy::new(
        &conn,
        FPRINT,
        "/net/reactivated/Fprint/Manager",
        "net.reactivated.Fprint.Manager",
    )
    .await?;
    let path: zbus::zvariant::OwnedObjectPath = manager.call("GetDefaultDevice", &()).await?;
    let device = zbus::Proxy::new(&conn, FPRINT, path, "net.reactivated.Fprint.Device").await?;
    let fingers: Vec<String> = device.call("ListEnrolledFingers", &("",)).await?;
    if fingers.is_empty() {
        return Ok(Some(FingerEvent::Unavailable));
    }
    device.call::<_, _, ()>("Claim", &("",)).await?;
    let result = async {
        let mut status = device.receive_signal("VerifyStatus").await?;
        device.call::<_, _, ()>("VerifyStart", &("any",)).await?;
        on_event(FingerEvent::Ready);
        while let Some(message) = status.next().await {
            let (result, done): (String, bool) = message.body().deserialize()?;
            match result.as_str() {
                "verify-match" => return Ok(Some(FingerEvent::Matched)),
                "verify-no-match" => {
                    on_event(FingerEvent::NoMatch);
                    if done {
                        device.call::<_, _, ()>("VerifyStop", &()).await?;
                        device.call::<_, _, ()>("VerifyStart", &("any",)).await?;
                    }
                }
                // Retry messages (swipe too short, finger not centered …) keep waiting.
                _ if !done => {}
                _ => return Ok(Some(FingerEvent::Unavailable)),
            }
        }
        Ok(Some(FingerEvent::Unavailable))
    }
    .await;
    let _ = device.call::<_, _, ()>("VerifyStop", &()).await;
    let _ = device.call::<_, _, ()>("Release", &()).await;
    result
}

// region PAM (libpam is part of every Linux system; no headers needed)

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

#[repr(C)]
struct PamConv {
    conv: unsafe extern "C" fn(
        c_int,
        *mut *const PamMessage,
        *mut *mut PamResponse,
        *mut c_void,
    ) -> c_int,
    appdata_ptr: *mut c_void,
}

/// Only the first field of `struct passwd` is read.
#[repr(C)]
struct Passwd {
    pw_name: *mut c_char,
}

#[link(name = "libpam.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conv: *const PamConv,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
}

unsafe extern "C" {
    fn getuid() -> u32;
    fn getpwuid(uid: u32) -> *mut Passwd;
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn strdup(s: *const c_char) -> *mut c_char;
}

/// Answers every prompt with the password (`appdata`); PAM frees the answers.
unsafe extern "C" fn converse(
    count: c_int,
    messages: *mut *const PamMessage,
    responses: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int {
    if count <= 0 || messages.is_null() || responses.is_null() {
        return PAM_CONV_ERR;
    }
    unsafe {
        let answers =
            calloc(count as usize, std::mem::size_of::<PamResponse>()) as *mut PamResponse;
        if answers.is_null() {
            return PAM_BUF_ERR;
        }
        for i in 0..count as usize {
            // Linux-PAM passes an array of pointers.
            let message = *messages.add(i);
            if message.is_null() {
                continue;
            }
            let style = (*message).msg_style;
            if style == PAM_PROMPT_ECHO_OFF || style == PAM_PROMPT_ECHO_ON {
                (*answers.add(i)).resp = strdup(appdata as *const c_char);
            }
        }
        *responses = answers;
    }
    PAM_SUCCESS
}

// endregion

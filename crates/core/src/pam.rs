//! In-process PAM authentication for the session lock.
//!
//! Talks to libpam directly (`pam_start` / `pam_authenticate` /
//! `pam_end`) with the `system-local-login` stack,
//! mirroring the QML shell's `PamContext`. The password is supplied
//! through a converse callback from a caller-owned buffer: it never
//! appears in argv, logs, or error messages, and response strings are
//! freed through `libc::free` as libpam expects.

#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr;

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conv: *const PamConv,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
    fn pam_strerror(_handle: *mut c_void, errnum: c_int) -> *const c_char;
}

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
    conv: Option<
        unsafe extern "C" fn(
            c_int,
            *const *const PamMessage,
            *mut *mut PamResponse,
            *mut c_void,
        ) -> c_int,
    >,
    appdata_ptr: *mut c_void,
}

const PAM_SUCCESS: c_int = 0;
const PAM_CONV_ERR: c_int = 19;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;

/// The password handed to the converse callback (owned by
/// [`authenticate`]'s stack frame for the duration of the call).
struct PasswordHolder {
    password: CString,
}

/// libpam conversation: answer every echo prompt with the password;
/// error/info messages get no response entry beyond a null resp.
unsafe extern "C" fn converse(
    num_msg: c_int,
    msg: *const *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata_ptr: *mut c_void,
) -> c_int {
    if num_msg <= 0 || msg.is_null() || resp.is_null() || appdata_ptr.is_null() {
        return PAM_CONV_ERR;
    }
    let holder = &*(appdata_ptr as *const PasswordHolder);
    let responses = unsafe {
        libc::calloc(num_msg as usize, std::mem::size_of::<PamResponse>()) as *mut PamResponse
    };
    if responses.is_null() {
        return PAM_CONV_ERR;
    }
    for i in 0..num_msg as isize {
        let message = unsafe { &**msg.add(i as usize) };
        let slot = unsafe { &mut *responses.add(i as usize) };
        slot.resp_retcode = 0;
        slot.resp = match message.msg_style {
            PAM_PROMPT_ECHO_OFF | PAM_PROMPT_ECHO_ON => {
                // libpam frees resp with free(3): hand it a strdup.
                let copy = unsafe { libc::strdup(holder.password.as_ptr()) };
                if copy.is_null() {
                    unsafe {
                        libc::free(responses as *mut c_void);
                    }
                    return PAM_CONV_ERR;
                }
                copy
            }
            _ => ptr::null_mut(),
        };
    }
    unsafe {
        *resp = responses;
    }
    PAM_SUCCESS
}

fn pam_error(handle: *mut c_void, code: c_int) -> String {
    let text = unsafe { pam_strerror(handle, code) };
    let message = if text.is_null() {
        "unknown PAM error".to_string()
    } else {
        unsafe { std::ffi::CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    };
    format!("pam: {message} ({code})")
}

/// Authenticate `user` against `/etc/pam.d/system-local-login`.
/// Runs synchronously: call from a worker thread, never the UI thread.
pub fn authenticate(user: &str, password: &str) -> Result<(), String> {
    let service = CString::new("system-local-login").expect("static service name");
    let user_c = CString::new(user).map_err(|_| "pam: user contains NUL".to_string())?;
    let holder = PasswordHolder {
        password: CString::new(password).map_err(|_| "pam: password contains NUL".to_string())?,
    };
    let conversation = PamConv {
        conv: Some(converse),
        appdata_ptr: &holder as *const PasswordHolder as *mut c_void,
    };
    let mut handle: *mut c_void = ptr::null_mut();
    let rc = unsafe {
        pam_start(
            service.as_ptr(),
            user_c.as_ptr(),
            &conversation,
            &mut handle,
        )
    };
    if rc != PAM_SUCCESS {
        return Err(pam_error(ptr::null_mut(), rc));
    }
    // Mirror Quickshell's PAM subprocess: `pam_authenticate` only.
    // (No pam_acct_mgmt: the account stack's pam_access/pam_time
    // depend on TTY/origin items a lock surface does not set, and
    // the QML shell's PamResult::Success is defined by auth alone.)
    let result = (|| {
        let rc = unsafe { pam_authenticate(handle, 0) };
        if rc != PAM_SUCCESS {
            return Err(pam_error(handle, rc));
        }
        Ok(())
    })();
    unsafe {
        pam_end(handle, PAM_SUCCESS);
    }
    result
}

/// The current user's login name (`USER`, then `LOGNAME`).
pub fn current_user() -> String {
    for var in ["USER", "LOGNAME"] {
        if let Ok(user) = std::env::var(var)
            && !user.is_empty()
        {
            return user;
        }
    }
    String::new()
}

/// Check the calling thread before creating a Wayland session lock.
/// The PAM worker inherits no_new_privs. Under that restriction the
/// setuid unix_chkpwd helper cannot read the local password database.
pub fn check_lock_environment() -> Result<(), String> {
    // SAFETY: this read-only prctl takes four unused zero arguments.
    let restriction = unsafe {
        libc::prctl(
            libc::PR_GET_NO_NEW_PRIVS,
            0_usize,
            0_usize,
            0_usize,
            0_usize,
        )
    };
    check_privilege_mode(restriction)?;
    if !configured() || current_user().is_empty() {
        return Err("PAM configuration or login name unavailable".into());
    }
    Ok(())
}

fn check_privilege_mode(mode: c_int) -> Result<(), String> {
    match mode {
        0 => Ok(()),
        1 => Err("refusing to lock: NoNewPrivs prevents PAM password verification. Start Zerodyne from the desktop session".into()),
        _ => Err("refusing to lock: cannot determine NoNewPrivs status".into()),
    }
}

/// Whether `/etc/pam.d/system-local-login` exists (the QML shell
/// treated a missing/unreadable stack file as "not configured").
pub fn configured() -> bool {
    std::path::Path::new("/etc/pam.d/system-local-login").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_restricted_or_unknown_privilege_mode() {
        assert!(check_privilege_mode(0).is_ok());
        assert!(check_privilege_mode(1).unwrap_err().contains("NoNewPrivs"));
        assert!(check_privilege_mode(-1).is_err());
    }

    #[test]
    fn configured_matches_system_file_presence() {
        assert_eq!(
            configured(),
            std::path::Path::new("/etc/pam.d/system-local-login").exists()
        );
    }

    #[test]
    fn current_user_falls_back_sensibly() {
        let user = current_user();
        assert!(
            !user.is_empty() || std::env::var("USER").unwrap_or_default().is_empty(),
            "user={user:?}"
        );
    }

    /// Manual check only (never in CI): prompts real PAM for the
    /// current user with a deliberately wrong password and expects a
    /// generic authentication failure — and no password in the error.
    #[test]
    #[ignore = "interactive PAM probe; run explicitly with a real password"]
    fn wrong_password_fails_without_leaking() {
        let user = current_user();
        let err = authenticate(&user, "definitely-wrong-zerodyne-probe").unwrap_err();
        assert!(!err.contains("definitely-wrong"), "leaked password: {err}");
    }
}

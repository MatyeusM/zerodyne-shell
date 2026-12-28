//! Interactive, local test of the shell's PAM path without a Wayland lock.
use std::io::IsTerminal;
use std::process::{Command, ExitCode};
use zerodyne_core::pam;

fn check() -> Result<(), String> {
    pam::check_lock_environment()?;
    if !std::io::stdin().is_terminal() {
        return Err("Run this check in your own interactive terminal".into());
    }
    let output = Command::new("/usr/bin/systemd-ask-password")
        .args([
            "--echo=no",
            "-n",
            "Zerodyne PAM test (desktop stays unlocked)",
        ])
        .stdin(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("Password prompt cancelled".into());
    }
    let password = String::from_utf8(output.stdout).map_err(|_| "Invalid UTF-8")?;
    let user = pam::current_user();
    std::thread::spawn(move || pam::authenticate(&user, &password))
        .join()
        .map_err(|_| "PAM worker failed")?
}

fn main() -> ExitCode {
    match check() {
        Ok(()) => {
            println!("PAM authentication succeeded. No lock requested.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

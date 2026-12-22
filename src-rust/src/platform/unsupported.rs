//! Hosts without a desktop adapter. The app runs: chat, research, Studio,
//! memory, voice and the local bridge. It cannot read or control other
//! windows, and it says so instead of failing in a platform-specific way.
//! Linux shares the `xdg-open` helpers here.
use super::*;
#[cfg(not(target_os = "linux"))]
use anyhow::bail;

#[cfg(not(target_os = "linux"))]
pub const UNAVAILABLE: &str =
    "Desktop control is not available on this operating system yet. Chat, research, Studio, memory and voice still work.";

#[cfg(not(target_os = "linux"))]
pub struct Native;

pub(crate) fn opener(target: &str) -> Result<()> {
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(target_os = "linux")]
    super::desktop_environment(&mut command);
    command.arg(target);
    ensure!(
        started(command, std::time::Duration::from_millis(1200)),
        "Could not open your default browser. Install xdg-utils or open the address yourself."
    );
    Ok(())
}

/// Starts a helper and reports whether it worked. `xdg-open` can stay for as
/// long as the browser it started, so one still running after `grace` has
/// opened it, and waiting longer would hold up the sign-in that asked.
fn started(mut command: std::process::Command, grace: std::time::Duration) -> bool {
    let Ok(mut child) = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    let end = std::time::Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Err(_) => return false,
            Ok(None) if std::time::Instant::now() >= end => break,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    true
}

#[cfg(test)]
#[test]
fn a_browser_that_stays_open_does_not_hold_up_sign_in() {
    use std::time::{Duration, Instant};
    let run = |script: &str| {
        let mut command = std::process::Command::new("sh");
        command.args(["-c", script]);
        let begun = Instant::now();
        (
            started(command, Duration::from_millis(300)),
            begun.elapsed(),
        )
    };
    let (ok, took) = run("exec sleep 3");
    assert!(ok && took < Duration::from_secs(2), "waited {took:?}");
    assert!(run("exit 0").0);
    assert!(!run("exit 3").0);
    assert!(!started(
        std::process::Command::new("/nonexistent/xdg-open"),
        Duration::from_millis(50)
    ));
}

#[cfg(not(target_os = "linux"))]
impl DesktopDriver for Native {
    fn permissions(&self) -> Permissions {
        Permissions::default()
    }
    fn permissions_page(&self, _: &str) -> Result<()> {
        bail!(UNAVAILABLE)
    }
    fn observe(&self, _: bool) -> Result<Frame> {
        bail!(UNAVAILABLE)
    }
    fn monitor(&self, _: Arc<Interlock>) -> Result<()> {
        Ok(())
    }
    fn dispatch(&self, _: &WindowInfo, _: &Action, _: &Interlock, _: u64) -> Result<()> {
        bail!(UNAVAILABLE)
    }
    fn require_control(&self) -> Result<()> {
        bail!(UNAVAILABLE)
    }
    fn open_url(&self, url: &str) -> Result<()> {
        ensure!(
            url.starts_with("https://") || url.starts_with("http://"),
            "Only web addresses can be opened"
        );
        opener(url)
    }
    fn launch_info(&self, _: Option<u32>) -> Result<LaunchInfo> {
        bail!(UNAVAILABLE)
    }
}

pub(crate) fn open_browser(url: &str) -> Result<()> {
    ensure!(
        url.starts_with("https://"),
        "Only secure addresses can be opened"
    );
    opener(url)
}

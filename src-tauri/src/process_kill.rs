//! Best-effort termination of child process trees.

pub fn configure_command(cmd: &mut tokio::process::Command) {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        cmd.as_std_mut().process_group(0);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = cmd;
}

#[cfg(windows)]
fn apply_win_no_window(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut c = std::process::Command::new("taskkill");
        c.args(["/PID", &pid.to_string(), "/T", "/F"]);
        apply_win_no_window(&mut c);
        let _ = c.status();
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(pid) = i32::try_from(pid) {
            // Each managed child starts a new process group with its PID.
            if unsafe { libc::kill(-pid, libc::SIGKILL) } != 0 {
                eprintln!("Failed to kill process group {pid}: {}", std::io::Error::last_os_error());
            }
        } else {
            eprintln!("Invalid process group ID: {pid}");
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    #[ignore]
    fn descendant() {
        let dir = std::path::PathBuf::from(std::env::var_os("V2T_TREE_TEST_DIR").unwrap());
        std::fs::write(dir.join("started"), b"started").unwrap();
        std::thread::sleep(Duration::from_secs(3));
        std::fs::write(dir.join("survived"), b"survived").unwrap();
    }

    #[test]
    #[ignore]
    fn parent() {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "process_kill::tests::descendant"])
            .spawn().unwrap();
        std::thread::sleep(Duration::from_secs(10));
    }

    #[tokio::test]
    async fn killing_managed_parent_also_kills_descendant() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = tokio::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--ignored", "--exact", "process_kill::tests::parent"])
            .env("V2T_TREE_TEST_DIR", dir.path())
            .kill_on_drop(true);
        configure_command(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let pid = child.id().unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !dir.path().join("started").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.expect("descendant did not start");
        kill_process_tree(pid);
        child.wait().await.unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(!dir.path().join("survived").exists(), "descendant survived");
    }
}

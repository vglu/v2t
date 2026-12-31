//! Best-effort termination of child process trees.

use std::io;
use tokio::process::{Child, Command};

/// Before the start of a program that [`kill_process_tree`] may end.
pub fn configure_command(cmd: &mut tokio::process::Command) {
    no_input(cmd);
    #[cfg(unix)]
    configure_process_group(cmd);
}

/// No program here is typed to. In a group of its own it is in the background of the
/// terminal the app was started from, and a read of that terminal (ffmpeg looks for a
/// `q`) would stop it for good.
fn no_input(cmd: &mut Command) {
    cmd.stdin(std::process::Stdio::null());
}

#[cfg(unix)]
fn configure_process_group(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.as_std_mut().process_group(0);
}

#[cfg(unix)]
fn group_of(pid: u32) -> Option<i32> {
    i32::try_from(pid).ok().filter(|pid| *pid > 1)
}

#[cfg(unix)]
fn kill_process_group(pid: u32) {
    let Some(pid) = group_of(pid) else {
        eprintln!("Invalid process group ID: {pid}");
        return;
    };
    if unsafe { libc::kill(-pid, libc::SIGKILL) } != 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ESRCH) {
            eprintln!("Failed to kill process group {pid}: {err}");
        }
    }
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
        let mut c = std::process::Command::new(crate::hardening::windows_system_tool("taskkill.exe"));
        c.args(["/PID", &pid.to_string(), "/T", "/F"]);
        apply_win_no_window(&mut c);
        let _ = c.status();
    }
    // Every caller starts the program as the leader of its own group.
    #[cfg(unix)]
    kill_process_group(pid);
}

/// Owns the termination target even after the immediate child exits.
pub(crate) struct StreamingProcessTree {
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
    #[cfg(not(windows))]
    pid: u32,
}

/// Whose fault a tree that was not started is (card 116): the program's, or ours around it.
#[derive(Debug)]
pub(crate) enum SpawnError {
    /// The program itself did not start.
    Start(io::Error),
    /// It could not be put under control (job object, resume, PID).
    Contain(io::Error),
}

impl StreamingProcessTree {
    #[cfg(not(windows))]
    pub(crate) fn spawn(cmd: &mut Command) -> Result<(Child, Self), SpawnError> {
        no_input(cmd);
        #[cfg(unix)]
        configure_process_group(cmd);
        let child = cmd.spawn().map_err(SpawnError::Start)?;
        let pid = spawned_pid(&child).map_err(SpawnError::Contain)?;
        Ok((child, Self { pid }))
    }

    #[cfg(windows)]
    pub(crate) fn spawn(cmd: &mut Command) -> Result<(Child, Self), SpawnError> {
        Self::spawn_with(cmd, resume_suspended_process)
    }

    /// `resume` is the seam of the tests.
    #[cfg(windows)]
    pub(crate) fn spawn_with(
        cmd: &mut Command,
        resume: fn(u32) -> io::Result<()>,
    ) -> Result<(Child, Self), SpawnError> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(SpawnError::Contain(io::Error::last_os_error()));
        }
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        // Assign before the first instruction so an early descendant cannot escape the job.
        no_input(cmd);
        let child = cmd
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .kill_on_drop(true)
            .spawn()
            .map_err(SpawnError::Start)?;
        let process = child
            .raw_handle()
            .ok_or_else(|| SpawnError::Contain(io::Error::other("Spawned process has no handle")))?;
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) } == 0 {
            return Err(SpawnError::Contain(io::Error::last_os_error()));
        }
        spawned_pid(&child).and_then(resume).map_err(SpawnError::Contain)?;
        Ok((child, Self { job }))
    }

    /// Card 156: long work that must not get in the person's way. The process runs below normal
    /// priority, and on Windows it also ends when the app does, however the app ends.
    pub(crate) fn in_background(&self, child: &Child) {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::{
                JobObjectExtendedLimitInformation, SetInformationJobObject,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            };
            use windows_sys::Win32::System::Threading::{SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS};

            if let Some(process) = child.raw_handle() {
                if unsafe { SetPriorityClass(process, BELOW_NORMAL_PRIORITY_CLASS) } == 0 {
                    eprintln!("Failed to lower the priority: {}", io::Error::last_os_error());
                }
            }
            // SAFETY: plain numbers; the handle is the job this tree owns.
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = unsafe {
                SetInformationJobObject(
                    self.job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&limits).cast(),
                    std::mem::size_of_val(&limits) as u32,
                )
            };
            if set == 0 {
                eprintln!("Failed to tie the process to the app: {}", io::Error::last_os_error());
            }
        }
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            if unsafe { libc::setpriority(libc::PRIO_PROCESS, pid, 10) } != 0 {
                eprintln!("Failed to lower the priority: {}", io::Error::last_os_error());
            }
        }
        #[cfg(not(any(windows, unix)))]
        let _ = child;
    }

    /// Returns when the program has ended. On unix it is left unreaped: its number, which is
    /// also the number of the group [`Self::kill`] ends, stays its own until `Child::wait`.
    /// So read the pipes first and `wait` last, and never `kill` after a `wait` has returned.
    pub(crate) async fn ended(&self, child: &mut Child) -> io::Result<()> {
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            while !has_ended(pid)? {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
        // The job object is held by a handle, so reaping frees nothing that `kill` names.
        #[cfg(not(unix))]
        child.wait().await?;
        Ok(())
    }

    pub(crate) fn kill(&self) {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::TerminateJobObject;

            if unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) } == 0 {
                eprintln!("Failed to terminate process job: {}", io::Error::last_os_error());
            }
        }
        #[cfg(unix)]
        kill_process_group(self.pid);
        #[cfg(not(any(windows, unix)))]
        kill_process_tree(self.pid);
    }
}

/// Looks at a child without reaping it (`WNOWAIT`).
#[cfg(unix)]
fn has_ended(pid: u32) -> io::Result<bool> {
    // SAFETY: a plain C struct, for which all zeroes is a value.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` lives for the call.
    if unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) } != 0 {
        let err = io::Error::last_os_error();
        return match err.kind() {
            io::ErrorKind::Interrupted => Ok(false),
            _ => Err(err),
        };
    }
    // SAFETY: filled by `waitid`, or still zero while the child runs.
    Ok(unsafe { info.si_pid() } != 0)
}

fn spawned_pid(child: &Child) -> io::Result<u32> {
    child
        .id()
        .ok_or_else(|| io::Error::other("Spawned process has no PID"))
}

#[cfg(windows)]
fn resume_suspended_process(pid: u32) -> io::Result<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    // Rust exposes the process handle, not the initial thread of the suspended child.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut found = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        if entry.th32OwnerProcessID == pid {
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if thread.is_null() {
                return Err(io::Error::last_os_error());
            }
            let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
            return if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            };
        }
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        found = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    Err(io::Error::last_os_error())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;

    /// `kill(-1)` would end every process of the user, `kill(0)` our own group.
    #[test]
    fn no_process_id_is_taken_for_everybody() {
        assert_eq!([0, 1, u32::MAX].map(group_of), [None; 3]);
        assert_eq!(group_of(2), Some(2));
    }

    /// Card 224, review: ffmpeg reads its input for a `q`.
    #[tokio::test]
    async fn a_program_gets_no_terminal_to_read() {
        let args = ["-c", "test /dev/stdin -ef /dev/null"].map(str::to_string);
        let never = tokio_util::sync::CancellationToken::new();
        let out = crate::pipeline::run_cmd("/bin/sh".as_ref(), &args, Duration::from_secs(60), &never);
        assert!(out.await.unwrap().status.success());
    }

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

    /// The runners that can kill the group of their program while they read its pipes.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Runner {
        Command,
        YtDlp,
        Separator,
        Whisper,
    }

    const RUNNERS: [Runner; 4] =
        [Runner::Command, Runner::YtDlp, Runner::Separator, Runner::Whisper];

    struct Silent;

    impl crate::progress::ProgressSink for Silent {
        fn emit(&self, _: crate::progress::JobEvent) {}
    }

    /// Runs the shell `script`, with `dir` as `$1`; true when the runner ended as cancelled.
    async fn cancelled_run(
        runner: Runner,
        script: &str,
        dir: &std::path::Path,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> bool {
        use crate::pipeline::JOB_CANCELLED_MSG;

        let shell = std::path::Path::new("/bin/sh");
        let dir_arg = dir.to_str().unwrap();
        let args = ["-c", script, "--", dir_arg].map(str::to_string);
        let long = Duration::from_secs(300);
        match runner {
            Runner::Command => crate::pipeline::run_cmd(shell, &args, long, cancel)
                .await
                .is_err_and(|e| e == JOB_CANCELLED_MSG),
            Runner::YtDlp => {
                let args = crate::yt_dlp_args::YtDlpArgs::for_source(
                    args[..2].to_vec(),
                    crate::yt_dlp_args::YtDlpConfigFiles::Read,
                    dir_arg,
                );
                crate::pipeline::run_yt_dlp_streaming(shell, &args, long, cancel, None, "test")
                    .await
                    .is_err_and(|e| e == JOB_CANCELLED_MSG)
            }
            Runner::Separator => {
                let mut cmd = Command::new(shell);
                cmd.args(&args);
                matches!(
                    crate::speakers_local::run_background(cmd, dir, cancel, &|_| {}).await,
                    Err(crate::speakers::SeparationError::Cancelled)
                )
            }
            Runner::Whisper => {
                let sink: crate::progress::SinkHandle = std::sync::Arc::new(Silent);
                crate::whisper_local::run_whisper_cli_with_progress(
                    shell, &args, long, cancel, &sink, "row-1", None,
                )
                .await
                .is_err_and(|e| e == JOB_CANCELLED_MSG)
            }
        }
    }

    async fn pid_from(file: std::path::PathBuf) -> i32 {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let text = std::fs::read_to_string(&file).unwrap_or_default();
                if let Ok(pid) = text.trim().parse() {
                    return pid;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the script wrote no process ID")
    }

    /// A process that is not reaped yet, ended or not, still has its number.
    fn has_number(pid: i32) -> bool {
        // SAFETY: signal 0 sends nothing.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// Card 224: the group of the program is empty, a process that left it holds the pipes.
    /// The cancel kills by the number of the program, so that number must still be its own.
    #[tokio::test]
    async fn the_number_of_an_ended_program_is_kept_until_its_pipes_close() {
        // `perl` leaves the group (macOS has no `setsid`); the shell ends only after that.
        let script = r#"echo $$ > "$1/leader"
perl -e 'setpgrp(0, 0); open F, ">", "$ARGV[0]/tmp"; print F $$; close F; rename "$ARGV[0]/tmp", "$ARGV[0]/escaped"; sleep 120' "$1" &
while [ ! -f "$1/escaped" ]; do sleep 0.05; done"#;
        let mut seen = Vec::new();
        for runner in RUNNERS {
            let dir = tempfile::tempdir().unwrap();
            let cancel = tokio_util::sync::CancellationToken::new();
            let trigger = async {
                let escaped = pid_from(dir.path().join("escaped")).await;
                let leader = pid_from(dir.path().join("leader")).await;
                // Time for the shell to end and for the runner to see that.
                tokio::time::sleep(Duration::from_secs(1)).await;
                let kept = has_number(leader);
                cancel.cancel();
                (leader, escaped, kept)
            };
            let (cancelled, (leader, escaped, kept)) =
                tokio::time::timeout(Duration::from_secs(60), async {
                    tokio::join!(cancelled_run(runner, script, dir.path(), &cancel), trigger)
                })
                .await
                .expect("the cancel did not end the run");
            // SAFETY: the sleeping process this test started.
            unsafe { libc::kill(escaped, libc::SIGKILL) };
            // And it is reaped in the end.
            let reaped = tokio::time::timeout(Duration::from_secs(10), async {
                while has_number(leader) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .is_ok();
            seen.push((runner, cancelled, kept, reaped));
        }
        assert_eq!(seen, RUNNERS.map(|runner| (runner, true, true, true)));
    }

    /// The program has ended, one of its group holds the pipes: the cancel ends that one.
    #[tokio::test]
    async fn cancel_ends_the_group_of_an_ended_program() {
        let script = r#"echo $$ > "$1/leader"
(sleep 3; : > "$1/survived") &"#;
        for runner in RUNNERS {
            let dir = tempfile::tempdir().unwrap();
            let cancel = tokio_util::sync::CancellationToken::new();
            let trigger = async {
                pid_from(dir.path().join("leader")).await;
                tokio::time::sleep(Duration::from_secs(1)).await;
                cancel.cancel();
            };
            let (cancelled, ()) =
                tokio::join!(cancelled_run(runner, script, dir.path(), &cancel), trigger);
            assert!(cancelled, "{runner:?}");
            tokio::time::sleep(Duration::from_secs(4)).await;
            assert!(!dir.path().join("survived").exists(), "{runner:?}: the group survived");
        }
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

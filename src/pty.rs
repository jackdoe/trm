use crate::ffi::*;
use std::collections::VecDeque;
use std::ffi::{CStr, c_int, c_void};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::ptr::null_mut;

pub const QUEUE_LIMIT: usize = 8 * 1024 * 1024;

struct Job(Child);

pub struct Pty {
    master: File,
    child: Job,
    pending: VecDeque<u8>,
}

fn check(result: c_int) -> io::Result<c_int> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
}

impl Pty {
    pub fn shell(cols: usize, rows: usize) -> io::Result<Self> {
        let pw = unsafe { getpwuid(getuid()) };
        let shell = unsafe {
            if !pw.is_null() && !(*pw).shell.is_null() && *(*pw).shell != 0 {
                CStr::from_ptr((*pw).shell).to_string_lossy().into_owned()
            } else {
                "/bin/zsh".into()
            }
        };
        let base = shell.rsplit('/').next().unwrap();
        let mut command = Command::new(&shell);
        command.arg0(format!("-{base}"));
        for (k, _) in std::env::vars_os() {
            let name = k.as_encoded_bytes();
            if name.starts_with(b"TRM_") || name.starts_with(b"DYLD_") || name == b"TERMCAP" {
                command.env_remove(k);
            }
        }
        command.env("TERM", "xterm-256color").env("COLORTERM", "truecolor").env("TERM_PROGRAM", "trm");
        if std::env::var_os("LANG").is_none() { command.env("LANG", "en_US.UTF-8"); }
        Self::spawn(command, cols, rows)
    }

    pub fn spawn(mut command: Command, cols: usize, rows: usize) -> io::Result<Self> {
        unsafe {
            let fd = check(posix_openpt(O_RDWR | O_NOCTTY))?;
            let master = File::from_raw_fd(fd);
            check(fcntl(fd, F_SETFD, FD_CLOEXEC))?;
            check(grantpt(fd))?;
            check(unlockpt(fd))?;
            let mut path = [0; 128];
            let result = check(ptsname_r(fd, path.as_mut_ptr(), path.len()))?;
            if result != 0 { return Err(io::Error::from_raw_os_error(result)) }
            let slave = File::from_raw_fd(check(open(path.as_ptr(), O_RDWR | O_NOCTTY | O_CLOEXEC))?);
            check(fcntl(fd, F_SETFL, O_NONBLOCK))?;
            Self::set_size(fd, cols, rows, 0, 0)?;
            command.stdin(slave.try_clone()?).stdout(slave.try_clone()?).stderr(slave);
            command.pre_exec(|| {
                check(setsid())?;
                check(ioctl(0, TIOCSCTTY, 0u64))?;
                signal(SIGCHLD, 0);
                signal(SIGPIPE, 0);
                Ok(())
            });
            let child = Job(command.spawn()?);
            Ok(Self { master, child, pending: VecDeque::new() })
        }
    }

    pub fn fd(&self) -> c_int { self.master.as_raw_fd() }

    fn set_size(fd: c_int, cols: usize, rows: usize, width: usize, height: usize) -> io::Result<()> {
        let ws = Winsize { row: rows as u16, col: cols as u16, xpix: width as u16, ypix: height as u16 };
        check(unsafe { ioctl(fd, TIOCSWINSZ, &ws) }).map(|_| ())
    }

    pub fn resize(&self, cols: usize, rows: usize, cw: usize, ch: usize) {
        let _ = Self::set_size(self.fd(), cols, rows, cols * cw, rows * ch);
    }

    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.master.read(buf)
    }

    pub fn queued(&self) -> bool { !self.pending.is_empty() }

    pub fn write(&mut self, bytes: &[u8]) {
        if bytes.len() > QUEUE_LIMIT - self.pending.len() { return }
        self.pending.extend(bytes);
        self.flush();
    }

    pub fn flush(&mut self) {
        while !self.pending.is_empty() {
            match self.master.write(self.pending.as_slices().0) {
                Ok(0) => break,
                Ok(n) => { self.pending.drain(..n); }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => { self.pending.clear(); break }
            }
        }
    }

    pub fn erase(&self) -> u8 { erase_byte(self.fd()) }

    pub fn cwd(&self) -> Option<String> {
        pid_cwd(unsafe { tcgetpgrp(self.fd()) }).or_else(|| pid_cwd(self.child.0.id() as c_int))
    }

    pub fn command(&self) -> Option<String> {
        let pid = unsafe { tcgetpgrp(self.fd()) };
        if pid <= 0 || pid == self.child.0.id() as c_int { return None }
        let name = argv0(pid).or_else(|| kcomm(pid))?;
        let base = name.rsplit('/').next()?.trim_start_matches('-');
        if base.is_empty() { return None }
        Some(base.into())
    }
}

#[cfg(test)]
impl Drop for Job {
    fn drop(&mut self) {
        for attempt in 0..100 {
            if !matches!(self.0.try_wait(), Ok(None)) { return }
            if attempt == 50 { let _ = self.0.kill(); }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if !std::thread::panicking() { panic!("PTY child did not exit") }
    }
}

fn pid_cwd(pid: c_int) -> Option<String> {
    if pid <= 0 { return None }
    let mut buf = [0u8; 2352];
    let n = unsafe { proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, buf.as_mut_ptr() as *mut c_void, buf.len() as c_int) };
    if n < 1176 { return None }
    let path = &buf[152..1176];
    let end = path.iter().position(|&b| b == 0).unwrap_or(path.len());
    if end == 0 { return None }
    Some(String::from_utf8_lossy(&path[..end]).into_owned())
}

fn argv0(pid: c_int) -> Option<String> {
    let mut mib = [CTL_KERN, KERN_PROCARGS2, pid];
    let mut buf = vec![0u8; 262144];
    let mut len = buf.len();
    let r = unsafe { sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr() as *mut c_void, &mut len, null_mut(), 0) };
    if r != 0 || len < 5 { return None }
    let buf = &buf[..len];
    let mut i = 4;
    while i < buf.len() && buf[i] != 0 { i += 1 }
    while i < buf.len() && buf[i] == 0 { i += 1 }
    let start = i;
    while i < buf.len() && buf[i] != 0 { i += 1 }
    if start == i { return None }
    Some(String::from_utf8_lossy(&buf[start..i]).into_owned())
}

fn kcomm(pid: c_int) -> Option<String> {
    let mut mib = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid];
    let mut buf = [0u8; 648];
    let mut len = buf.len();
    let r = unsafe { sysctl(mib.as_mut_ptr(), 4, buf.as_mut_ptr() as *mut c_void, &mut len, null_mut(), 0) };
    if r != 0 || len < 260 { return None }
    let comm = &buf[243..260];
    let end = comm.iter().position(|&b| b == 0).unwrap_or(comm.len());
    if end == 0 { return None }
    Some(String::from_utf8_lossy(&comm[..end]).into_owned())
}

fn erase_byte(fd: c_int) -> u8 {
    let mut tio = Termios { iflag: 0, oflag: 0, cflag: 0, lflag: 0, cc: [0; 20], ispeed: 0, ospeed: 0 };
    let e = if unsafe { tcgetattr(fd, &mut tio) } == 0 { tio.cc[VERASE] } else { 0x7f };
    if e == 0 || e == 0xff { 0x7f } else { e }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_cwd_offsets() {
        let cwd = pid_cwd(std::process::id() as c_int).unwrap();
        assert_eq!(cwd, std::env::current_dir().unwrap().to_string_lossy());
    }

    #[test]
    fn argv0_of_self() {
        let name = argv0(std::process::id() as c_int).unwrap();
        assert!(name.rsplit('/').next().unwrap().starts_with("trm"), "{}", name);
    }

    #[test]
    fn kcomm_of_setuid_top() {
        assert!(kcomm(std::process::id() as c_int).unwrap().starts_with("trm"));
        let mut out = std::process::Command::new("/usr/bin/top")
            .args(["-l", "1", "-n", "0"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = out.id() as c_int;
        std::thread::sleep(std::time::Duration::from_millis(200));
        let name = kcomm(pid);
        let _ = out.kill();
        let _ = out.wait();
        assert_eq!(name.as_deref(), Some("top"));
    }

}

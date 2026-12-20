use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

const REMOVED: u32 = libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_REVOKE;

pub struct FileWatch {
    queue: OwnedFd,
    _file: File,
    stop: UnixStream,
}

impl FileWatch {
    pub fn new(path: &Path) -> io::Result<(Self, UnixStream)> {
        let file = File::open(path)?;
        let (stop, cancel) = UnixStream::pair()?;
        let fd = unsafe { libc::kqueue() };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        let add = |fd: i32, filter, fflags| libc::kevent {
            ident: fd as usize,
            filter,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let events = [
            add(file.as_raw_fd(), libc::EVFILT_VNODE, libc::NOTE_WRITE | libc::NOTE_EXTEND | REMOVED),
            add(stop.as_raw_fd(), libc::EVFILT_READ, 0),
        ];
        let result = unsafe {
            libc::kevent(queue.as_raw_fd(), events.as_ptr(), events.len() as i32, std::ptr::null_mut(), 0, std::ptr::null())
        };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok((Self { queue, _file: file, stop }, cancel))
    }

    pub fn wait(&mut self) -> io::Result<bool> {
        loop {
            let mut event = std::mem::MaybeUninit::uninit();
            let count = unsafe {
                libc::kevent(self.queue.as_raw_fd(), std::ptr::null(), 0, event.as_mut_ptr(), 1, std::ptr::null())
            };
            if count == -1 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted { continue; }
                return Err(error);
            }
            if count != 1 { continue; }
            let event = unsafe { event.assume_init() };
            if event.ident == self.stop.as_raw_fd() as usize {
                return Ok(false);
            }
            if event.flags & (libc::EV_ERROR | libc::EV_EOF) != 0 || event.fflags & REMOVED != 0 {
                return Err(io::Error::other("The watched file was closed or replaced."));
            }
            return Ok(true);
        }
    }
}

fn process_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    let read = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    if read != size { return None; }
    Some(unsafe { info.assume_init() })
}

fn started(info: &libc::proc_bsdinfo) -> i64 {
    (info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec) as i64
}

pub fn process_start(pid: i32) -> Option<i64> {
    process_info(pid).as_ref().map(started)
}

pub fn existing_sheet_readers(path: &Path) -> io::Result<Vec<(i32, i64)>> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    unsafe extern "C" {
        fn proc_listpidspath(kind: u32, uid: u32, path: *const libc::c_char, flags: u32,
            buffer: *mut libc::c_void, size: i32) -> i32;
    }
    const PROC_UID_ONLY: u32 = 4;
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut pids = [0i32; 64];
    let bytes = unsafe {
        proc_listpidspath(PROC_UID_ONLY, libc::getuid(), path.as_ptr(), 0,
            pids.as_mut_ptr().cast(), size_of_val(&pids) as i32)
    };
    if bytes < 0 { return Err(io::Error::last_os_error()); }
    Ok(pids.into_iter().take(bytes as usize / size_of::<i32>()).filter_map(|pid| {
        if pid == std::process::id() as i32 { return None; }
        let info = process_info(pid)?;
        let name = info.pbi_comm.map(|c| c as u8);
        let name = name.split(|&c| c == 0).next()?;
        (name.eq_ignore_ascii_case(b"sheet") || name.eq_ignore_ascii_case(b"sheet-mcp"))
            .then(|| (pid, started(&info)))
    }).collect())
}

use std::{
    ffi::{CStr, OsStr, c_int, c_void},
    mem,
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr,
    sync::LazyLock,
};

#[derive(Debug, Default)]
pub struct Process {
    pub executable: Option<PathBuf>,
    pub responsible: Option<PathBuf>,
    pub ancestors: Vec<PathBuf>,
    pub arguments: Vec<String>,
}

pub fn inspect(pid: i32) -> Process {
    Process {
        executable: executable(pid),
        responsible: responsible_pid(pid).and_then(executable),
        ancestors: ancestors(pid),
        arguments: arguments(pid).unwrap_or_default(),
    }
}

fn executable(pid: i32) -> Option<PathBuf> {
    let mut buffer = vec![0_u8; usize::try_from(libc::PROC_PIDPATHINFO_MAXSIZE).ok()?];
    // SAFETY: the pointer and size describe a writable buffer.
    let length = unsafe {
        libc::proc_pidpath(
            pid,
            buffer.as_mut_ptr().cast(),
            u32::try_from(buffer.len()).ok()?,
        )
    };
    let length = usize::try_from(length).ok().filter(|&length| length > 0)?;
    Some(PathBuf::from(OsStr::from_bytes(&buffer[..length])))
}

fn responsible_pid(pid: i32) -> Option<i32> {
    type Lookup = unsafe extern "C" fn(c_int) -> c_int;
    static LOOKUP: LazyLock<Option<Lookup>> = LazyLock::new(|| {
        const NAME: &CStr = c"responsibility_get_pid_responsible_for_pid";
        // SAFETY: the name is a valid C string.
        let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, NAME.as_ptr()) };
        // SAFETY: when present, the symbol takes a pid and returns a pid.
        (!symbol.is_null()).then(|| unsafe { mem::transmute::<*mut c_void, Lookup>(symbol) })
    });
    let lookup = (*LOOKUP)?;
    // SAFETY: the function accepts any pid and returns a negative number on failure.
    Some(unsafe { lookup(pid) }).filter(|&responsible| responsible > 0)
}

fn ancestors(pid: i32) -> Vec<PathBuf> {
    const MAX_DEPTH: usize = 32;
    std::iter::successors(parent(pid), |&pid| parent(pid))
        .take(MAX_DEPTH)
        .filter_map(executable)
        .collect()
}

fn parent(pid: i32) -> Option<i32> {
    // SAFETY: proc_bsdinfo is plain data, so all zeroes is a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { mem::zeroed() };
    let size = c_int::try_from(mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: the pointer and size describe a writable proc_bsdinfo.
    let written =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if written != size {
        return None;
    }
    i32::try_from(info.pbi_ppid).ok().filter(|&pid| pid > 1)
}

fn arguments(pid: i32) -> Option<Vec<String>> {
    let mut query = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size = 0;
    // SAFETY: a null buffer asks only for the required size.
    let status = unsafe {
        libc::sysctl(
            query.as_mut_ptr(),
            3,
            ptr::null_mut(),
            &raw mut size,
            ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    let mut buffer = vec![0_u8; size];
    // SAFETY: the pointer and size describe a writable buffer.
    let status = unsafe {
        libc::sysctl(
            query.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &raw mut size,
            ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    buffer.truncate(size);
    parse_arguments(&buffer)
}

fn parse_arguments(buffer: &[u8]) -> Option<Vec<String>> {
    let (count, rest) = buffer.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let path_end = rest.iter().position(|&byte| byte == 0)?;
    let padding = rest[path_end..].iter().position(|&byte| byte != 0)?;
    // The environment follows the arguments, so never read past the count.
    let arguments = rest[path_end + padding..]
        .split(|&byte| byte == 0)
        .take(count)
        .map(|argument| String::from_utf8_lossy(argument).into_owned())
        .collect();
    Some(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_arguments_but_not_the_environment() {
        let mut buffer = 2_i32.to_ne_bytes().to_vec();
        buffer.extend_from_slice(b"/usr/bin/node\0\0\0\0node\0app.js\0SECRET=1\0");
        assert_eq!(parse_arguments(&buffer).unwrap(), ["node", "app.js"]);
    }

    #[test]
    fn rejects_truncated_argument_data() {
        assert_eq!(parse_arguments(b"\x01\0"), None);
        assert_eq!(parse_arguments(b"\x01\0\0\0/usr/bin/node"), None);
    }

    #[test]
    fn inspects_the_current_process() {
        let pid = i32::try_from(std::process::id()).unwrap();
        let process = inspect(pid);
        let expected = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert_eq!(process.executable.unwrap(), expected);
        assert!(process.arguments.iter().cloned().eq(std::env::args()));
        let parent = i32::try_from(std::os::unix::process::parent_id()).unwrap();
        assert_eq!(process.ancestors.first(), executable(parent).as_ref());
    }
}

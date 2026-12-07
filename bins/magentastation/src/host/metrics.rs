use super::ipc;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone)]
pub struct Measurement {
    pub value: Option<u64>,
    reason: Option<String>,
    observed: u64,
}

impl Measurement {
    fn sample(result: std::io::Result<u64>) -> Self {
        let (value, reason) = match result {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error.to_string())),
        };
        Self {
            value,
            reason,
            observed: ipc::monotonic_ms(),
        }
    }
    pub fn json(&self) -> Value {
        json!({"value":self.value,"reason":self.reason,"age_ms":ipc::monotonic_ms().saturating_sub(self.observed)})
    }
    pub fn age_ms(&self) -> u64 {
        ipc::monotonic_ms().saturating_sub(self.observed)
    }
}

#[derive(Clone)]
pub struct Resources {
    pub disk_free: Measurement,
    pub host_rss: Measurement,
}

impl Resources {
    pub fn collect(database: &Path) -> Self {
        let parent = database.parent().unwrap_or(Path::new("."));
        let directory = parent.ancestors().find(|candidate| candidate.is_dir()).unwrap_or(parent);
        Self {
            disk_free: Measurement::sample(disk_free(directory)),
            host_rss: Measurement::sample(host_rss()),
        }
    }
}

#[cfg(windows)]
fn disk_free(directory: &Path) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(directory: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let path = directory.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
    let mut available = 0;
    if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(available)
    }
}

#[cfg(windows)]
fn host_rss() -> std::io::Result<u64> {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        peak_paged_pool: usize,
        paged_pool: usize,
        peak_nonpaged_pool: usize,
        nonpaged_pool: usize,
        page_file: usize,
        peak_page_file: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, counters: *mut Counters, size: u32) -> i32;
    }
    let mut counters = Counters {
        size: std::mem::size_of::<Counters>() as u32,
        ..Default::default()
    };
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, std::mem::size_of::<Counters>() as u32) } == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(counters.working_set as u64)
    }
}

#[cfg(unix)]
fn disk_free(directory: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    u64::try_from(u128::from(stat.f_bavail) * u128::from(stat.f_frsize))
        .map_err(|_| std::io::Error::other("disk-space measurement overflow"))
}

#[cfg(target_os = "linux")]
fn host_rss() -> std::io::Result<u64> {
    let text = std::fs::read_to_string("/proc/self/statm")?;
    let pages = text
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| std::io::Error::other("resident page count unavailable"))?
        .parse::<u64>()
        .map_err(std::io::Error::other)?;
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page_size <= 0 {
        return Err(std::io::Error::other("page size unavailable"));
    }
    pages
        .checked_mul(page_size as u64)
        .ok_or_else(|| std::io::Error::other("resident memory measurement overflow"))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn host_rss() -> std::io::Result<u64> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "resident-memory measurement is unavailable on this platform",
    ))
}

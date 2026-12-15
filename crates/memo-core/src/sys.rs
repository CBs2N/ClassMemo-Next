//! 平台相关的零散工具。

/// 判断进程是否还活着。
///
/// Windows 没有 POSIX 的 `kill(pid, 0)`，用 `OpenProcess` 探测：
/// 能打开句柄说明进程存在；`ERROR_ACCESS_DENIED` 也说明进程存在（只是没权限）。
#[cfg(windows)]
pub fn pid_alive(pid: i64) -> bool {
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_ACCESS_DENIED: i32 = 5;

    extern "system" {
        fn OpenProcess(
            desired_access: u32,
            inherit_handle: i32,
            process_id: u32,
        ) -> isize;
        fn CloseHandle(handle: isize) -> i32;
    }

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if handle == 0 {
            // 拿不到句柄：区分"没权限"（进程在）和"进程不存在"
            return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED);
        }
        CloseHandle(handle);
        true
    }
}

/// 判断进程是否还活着（非 Windows 平台不需要额外处理）
#[cfg(not(windows))]
pub fn pid_alive(pid: i64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(windows))]
use std::path::Path;

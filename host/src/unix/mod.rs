//! What the host needs from Linux, and on macOS from Darwin (see the cfg branches).
pub mod browser;
#[cfg(target_arch = "x86_64")]
pub mod code;
pub mod fs;
pub mod gl;
pub mod link;
#[cfg(target_os = "linux")]
#[path = "one.rs"]
pub mod one;
#[cfg(target_os = "macos")]
#[path = "one_mac.rs"]
pub mod one;
#[cfg(target_os = "linux")]
#[path = "page.rs"]
pub mod page;
#[cfg(target_os = "macos")]
#[path = "page_mac.rs"]
pub mod page;
#[cfg(target_os = "linux")]
pub mod screen;
pub mod sock;
#[cfg(target_os = "linux")]
mod sound;
#[cfg(target_os = "linux")]
mod window;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "macos")]
pub mod window_mac;
use std::os::fd::AsRawFd;

/// Linux error numbers that the guest and the core expect, from the ones this system gives.
#[cfg(target_os = "linux")]
pub fn errno(e: i32) -> i32 { e }
#[cfg(target_os = "macos")]
pub fn errno(e: i32) -> i32 {
    match e {
        0 => 0, 1..=10 => e, 11 => 35, 12..=34 => e, 35 => 11, 36 => 115, 37 => 114, 38 => 88, 39 => 89, 40 => 90, 41 => 91, 42 => 92,
        43 => 93, 44 => 94, 45 => 95, 46 => 96, 47 => 97, 48 => 98, 49 => 99, 50 => 100, 51 => 101, 52 => 102, 53 => 103, 54 => 104,
        55 => 105, 56 => 106, 57 => 107, 58 => 108, 59 => 109, 60 => 110, 61 => 111, 62 => 40, 63 => 36, 64 => 112, 65 => 113, 66 => 39,
        68 => 87, 69 => 122, 70 => 116, 77 => 37, 78 => 38, 84 => 75, 89 => 125, 90 => 43, 91 => 42, 92 => 84, 94 => 74, 95 => 72,
        96 => 61, 97 => 67, 98 => 63, 99 => 60, 100 => 71, 101 => 62, 104 => 131, 105 => 130, e => e,
    }
}
/// Zero a page range of anonymous memory. Linux's MADV_DONTNEED does that;
/// Darwin's leaves dirty anonymous pages alone, so remap them in place.
#[cfg(target_os = "linux")]
pub fn zero_pages(a: usize, n: usize, _prot: i32) -> bool {
    unsafe { libc::madvise(a as *mut _, n, libc::MADV_DONTNEED) == 0 }
}
#[cfg(target_os = "macos")]
pub fn zero_pages(a: usize, n: usize, _prot: i32) -> bool { fs::wipe(a, n); true }

/// The program's own code and that of the C library: what starting up has mapped goes, what is used comes back.
pub fn init() {
    // apps have hundreds of files open, and many systems let a program have a thousand unless it asks for more
    unsafe { let mut l: libc::rlimit = std::mem::zeroed(); if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 && l.rlim_cur < 32768 { l.rlim_cur = l.rlim_max.min(32768); libc::setrlimit(libc::RLIMIT_NOFILE, &l); } }
    #[cfg(target_os = "linux")]
    for l in std::fs::read_to_string("/proc/self/maps").unwrap_or_default().lines() { let w: Vec<&str> = l.split_whitespace().collect(); if w.len() > 5 && w[5].starts_with('/') && !w[1].contains('w') { if let Some((a, e)) = w[0].split_once('-') { if let (Ok(a), Ok(e)) = (usize::from_str_radix(a, 16), usize::from_str_radix(e, 16)) { exact(a, e - a); if w[1].contains('x') { fs::note(a, e - a); unsafe { libc::madvise(a as *mut _, e - a, libc::MADV_DONTNEED); } } } } } }
}
/// Linux maps sixteen pages of a file for every one that is touched, if it has them at hand. Most of
/// them are never looked at, but they count as ours, and dropping them does not help for long. What
/// userfaultfd watches is mapped page by page. So this asks for a kind of watching that does nothing
/// else (Linux 6.7; before that everything stays as it is).
#[cfg(target_os = "linux")]
pub fn exact(a: usize, n: usize) {
    use std::sync::atomic::*;
    static FD: AtomicI32 = AtomicI32::new(-1);
    if FD.load(Ordering::Relaxed) == -1 {
        // only for faults of this program itself: that needs no privileges
        let f = unsafe { libc::syscall(libc::SYS_userfaultfd, libc::O_CLOEXEC | 1) } as i32;
        let mut api = [0xaau64, 1 << 15, 0];
        FD.store(if f >= 0 && unsafe { libc::ioctl(f, 0xc018_aa3f, api.as_mut_ptr()) } == 0 { f } else { -2 }, Ordering::Relaxed);
    }
    let f = FD.load(Ordering::Relaxed);
    if f >= 0 { let mut r = [a as u64, ((n + 4095) & !4095) as u64, 2, 0]; unsafe { libc::ioctl(f, 0xc020_aa00, r.as_mut_ptr()); } }
}
/// macOS has no userfaultfd: mapped files stay as they are.
#[cfg(target_os = "macos")]
pub fn exact(_a: usize, _n: usize) {}
pub fn random(b: &mut [u8]) { use std::io::Read; std::fs::File::open("/dev/urandom").unwrap().read_exact(b).unwrap(); }
/// There is nothing here that seals something for a user: his files are his.
pub fn seal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
pub fn unseal(b: &[u8]) -> Option<Vec<u8>> { Some(b.to_vec()) }
/// A file that nobody else can read
pub fn private(p: &str, b: &[u8]) -> std::io::Result<()> { use std::io::Write; use std::os::unix::fs::OpenOptionsExt; let _ = std::fs::remove_file(p); std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?.write_all(b) }
/// Give the pages of mapped files back.
pub fn forget(d: &[u8]) { if !fs::is_file(d) { return; } let a = (d.as_ptr() as usize + 4095) & !4095; let e = (d.as_ptr() as usize + d.len()) & !4095; if e > a { unsafe { libc::madvise(a as *mut _, e - a, libc::MADV_DONTNEED); } } }
/// Memory for translated code, for the whole program: 8 MiB are enough for everything that apps run often, only games get all of it.
#[cfg(target_arch = "x86_64")]
pub fn translate() -> Result<(), &'static str> { page::catch(); code::provide(64 << 20, std::env::var("TINYDROID_JIT").map_or(false, |v| v == "less"), page::guest().0) }
/// The same for code made from Java. Address space: how much of it may be used is up to the core.
#[cfg(target_arch = "x86_64")]
pub fn java_code() -> Result<tinydroid_core::dj::Space, &'static str> { page::catch(); code::java(64 << 20, 16 << 20) }
/// What the system says about the memory, for the log: nothing that is not known here
pub fn parts() -> String { String::new() }
/// KiB in memory, and what of it is pages of files
#[cfg(target_os = "linux")]
pub fn resident() -> (u64, u64) { let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default(); let mut w = s.split(' ').skip(1).map(|v| v.parse::<u64>().unwrap_or(0) * 4); let (r, f) = (w.next().unwrap_or(0), w.next().unwrap_or(0)); (r, f.saturating_sub((tinydroid_core::a64::jit::held() + tinydroid_core::dj::held()) as u64 >> 10)) }
/// KiB resident and KiB belonging to mapped files: from the task's basic info on macOS (files are reported as 0 for now)
#[cfg(target_os = "macos")]
pub fn resident() -> (u64, u64) {
    unsafe {
        let mut info: libc::mach_task_basic_info = std::mem::zeroed();
        let mut n = libc::MACH_TASK_BASIC_INFO_COUNT;
        if libc::task_info(libc::mach_task_self(), libc::MACH_TASK_BASIC_INFO, &mut info as *mut _ as libc::task_info_t, &mut n) == 0 {
            (info.resident_size >> 10, 0)
        } else {
            (0, 0)
        }
    }
}
/// What the process has for itself, and pages of files; in KiB
pub fn shown() -> (u64, u64) { let (r, f) = resident(); (r.saturating_sub(f), f) }
/// What this computer is, for the statistics: its system, bytes of memory, how many threads its processors have, and whether they are ARM. A program for x86-64 that is translated there sees
/// another processor, but the kernel says what it was made for (Linux 6.1; before that nobody does)
#[cfg(target_os = "linux")]
pub fn kind() -> (String, u64, usize, bool) {
    let r = ["/etc/os-release", "/usr/lib/os-release"].iter().find_map(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let of = |k: &str| r.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").trim_matches(['"', '\'']);
    let has = |k| unsafe { libc::sysconf(k) }.max(0) as u64;
    let arm = cfg!(target_arch = "aarch64") || std::fs::read_to_string("/proc/sys/kernel/arch").is_ok_and(|a| a.trim() == "aarch64");
    (format!("{} {}", if of("ID=").is_empty() { "linux" } else { of("ID=") }, of("VERSION_ID=")), has(libc::_SC_PHYS_PAGES) * has(libc::_SC_PAGESIZE), has(libc::_SC_NPROCESSORS_ONLN) as usize, arm)
}
/// The same on macOS, from sysctl (`kern.osproductversion`, `hw.memsize`, `hw.ncpu`).
#[cfg(target_os = "macos")]
pub fn kind() -> (String, u64, usize, bool) {
    fn num(name: &std::ffi::CStr) -> u64 {
        let mut v: u64 = 0;
        let mut n = std::mem::size_of::<u64>();
        unsafe { if libc::sysctlbyname(name.as_ptr(), &mut v as *mut _ as *mut _, &mut n, std::ptr::null_mut(), 0) != 0 { 0 } else { v } }
    }
    fn text(name: &std::ffi::CStr) -> String {
        let mut n: libc::size_t = 0;
        unsafe { if libc::sysctlbyname(name.as_ptr(), std::ptr::null_mut(), &mut n, std::ptr::null_mut(), 0) != 0 || n == 0 { return String::new(); } }
        let mut b = vec![0u8; n as usize];
        unsafe { if libc::sysctlbyname(name.as_ptr(), b.as_mut_ptr() as *mut _, &mut n, std::ptr::null_mut(), 0) != 0 { return String::new(); } }
        b.truncate(n as usize);
        String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).into_owned()
    }
    let ver = text(c"kern.osproductversion");
    let mem = num(c"hw.memsize");
    let ncpu = num(c"hw.ncpu") as usize;
    let arm = cfg!(target_arch = "aarch64") || num(c"hw.optional.arm64") != 0;
    (format!("macos {ver}"), mem, ncpu, arm)
}
/// The most that was resident at any time, in KiB
#[cfg(target_os = "linux")]
pub fn most() -> u64 { std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().split(' ').next()?.parse().ok())).unwrap_or(0) }
/// The largest resident size so far, in KiB (`ru_maxrss` is in bytes on macOS)
#[cfg(target_os = "macos")]
pub fn most() -> u64 { unsafe { let mut u: libc::rusage = std::mem::zeroed(); libc::getrusage(libc::RUSAGE_SELF, &mut u); (u.ru_maxrss as u64) >> 10 } }
/// Resident, proportional, private and written, of files; in KiB
#[cfg(target_os = "linux")]
pub fn usage() -> (u64, u64, u64, u64) {
    let s = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let g = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0);
    (g("Rss:"), g("Pss:"), g("Private_Dirty:"), g("Pss_File:"))
}
/// (rss, pss, private dirty, file): on macOS only the resident size is known here
#[cfg(target_os = "macos")]
pub fn usage() -> (u64, u64, u64, u64) { let (r, f) = resident(); (r, r, r.saturating_sub(f), f) }
/// Bytes that this process has made the kernel write to a disk, now or soon. It goes on counting over `again`.
#[cfg(target_os = "linux")]
pub fn written() -> u64 { let s = std::fs::read_to_string("/proc/self/io").unwrap_or_default(); let g = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0); g("write_bytes:").saturating_sub(g("cancelled_write_bytes:")) }
#[cfg(target_os = "macos")]
pub fn written() -> u64 { 0 }
/// The mappings that hold most resident memory.
#[cfg(target_os = "linux")]
pub fn maps() {
    let s = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let mut v: std::collections::HashMap<String, [u64; 3]> = Default::default();
    let mut cur = String::new();
    for l in s.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        if w.len() >= 5 && w[0].contains('-') && w[1].len() == 4 { cur = w.get(5).map_or("(anonymous)".into(), |x| x.rsplit('/').next().unwrap().to_string()); }
        else if w.len() >= 2 { let n = w[1].parse().unwrap_or(0); let e = v.entry(cur.clone()).or_default(); match w[0] { "Rss:" => e[0] += n, "Size:" => e[1] += n, "Private_Dirty:" => e[2] += n, _ => {} } }
    }
    let mut v: Vec<_> = v.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1[0]));
    for (n, r) in v.iter().take(18) { println!("    {:>7} KiB resident ({:>6} dirty) of {:>7}  {n}", r[0], r[2], r[1]); }
}
/// On macOS the list of mappings is not printed.
#[cfg(target_os = "macos")]
pub fn maps() {}
/// What this computer calls its time zone, a line for each name, and minutes east of Greenwich in the last one (core/src/zone.rs)
pub fn zone() -> String {
    let link = std::fs::read_link("/etc/localtime").or_else(|_| std::fs::read_link("/var/db/timezone/zoneinfo")).ok().and_then(|p| Some(p.to_str()?.split_once("zoneinfo/")?.1.to_string()));
    let v = [std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').rsplit("zoneinfo/").next().unwrap_or("").to_string()), link, std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_string()), east().map(|m| format!("{m:+}"))];
    v.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}
fn east() -> Option<i32> { unsafe { let t = libc::time(std::ptr::null_mut()); let mut m: libc::tm = std::mem::zeroed(); if libc::localtime_r(&t, &mut m).is_null() { None } else { Some((m.tm_gmtoff / 60) as i32) } } }
/// The languages of this computer, the best one first
pub fn languages() -> String {
    #[cfg(target_os = "macos")]
    {
        // Darwin keeps the chosen language in the user's defaults, not in the C library's
        // environment; an empty answer is the guest's own.
        let apple = std::process::Command::new("defaults").args(["read", "-g", "AppleLanguages"]).output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
        let list: Vec<String> = apple.trim().trim_start_matches('(').trim_end_matches(')').split(',').map(|l| l.trim().trim_matches('"').to_string()).filter(|l| !l.is_empty()).collect();
        let v: Vec<String> = list.iter().map(|l| l.trim_end_matches(".bom").trim_end_matches(".BIN").replace('_', "-")).collect();
        let main = v.first().cloned().unwrap_or_else(|| std::env::var("LANG").ok().map(|l| l.split('.').next().unwrap_or("").to_string()).unwrap_or_else(|| "en".into()));
        tinydroid_core::machine::languages(&[main.clone()], &main)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let of = |v: &[&str]| v.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default().split('.').next().unwrap().replace('_', "-");
        let main = of(&["LC_ALL", "LC_MESSAGES", "LANG"]);
        let mut v = vec![main.clone()];
        if main != "C" && !main.is_empty() { v.splice(0..0, std::env::var("LANGUAGE").unwrap_or_default().split(':').map(|l| l.replace('_', "-"))); }
        tinydroid_core::machine::languages(&v, &of(&["LC_ALL", "LC_TIME", "LANG"]))
    }
}
/// Has its clock 24 hours? None: as the language has it
pub fn hours() -> Option<bool> { None }
/// Seconds of work so far
pub fn cpu() -> f64 { unsafe { let mut u: libc::rusage = std::mem::zeroed(); libc::getrusage(libc::RUSAGE_SELF, &mut u); (u.ru_utime.tv_sec + u.ru_stime.tv_sec) as f64 + (u.ru_utime.tv_usec + u.ru_stime.tv_usec) as f64 / 1e6 } }
/// The same in ns, as exact as there is
pub fn spent() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// The same for this thread alone
pub fn alone() -> u64 { unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t); t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64 } }
/// A whole file in memory, page by page as it is read.
pub fn map(p: &str) -> Result<&'static [u8], String> {
    let f = std::fs::File::open(p).map_err(|e| format!("{p}: {e}"))?;
    let n = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    unsafe {
        let a = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        if a == libc::MAP_FAILED { return Err(format!("{p}: mmap")); }
        libc::madvise(a, n, libc::MADV_RANDOM);
        exact(a as usize, n);
        fs::note(a as usize, n);
        #[cfg(feature = "lazy")]
        fs::hide(a as usize, n);
        Ok(std::slice::from_raw_parts(a as *const u8, n))
    }
}
/// Start this program again in the same process, with other arguments.
pub fn again(args: &[String]) -> ! { use std::os::unix::process::CommandExt; one::keep(); let exe = if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe().unwrap_or_else(|_| "/proc/self/exe".into()) }; let e = std::process::Command::new(exe).args(args).exec(); panic!("exec: {e}") }
/// A game runs: this process may take more of the computer than others. Not without asking somebody here.
pub fn game(_on: bool) {}
pub fn crowd() { sock::crowd(); }
/// Keep a socket open over `again`.
pub fn inherit(s: sock::Sock) { unsafe { libc::fcntl(s, libc::F_SETFD, 0); } }

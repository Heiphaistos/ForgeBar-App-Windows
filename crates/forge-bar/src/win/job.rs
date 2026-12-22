//! Job Windows « tuer à la fermeture » (repris de PureRGB `job.rs`) : fermer le job tue tous
//! ses processus, petits-enfants compris. Sert aux commandes des widgets : `child.kill()` ne
//! tue que `cmd`, ce qu'il a lancé restait orphelin. Appels kernel32 directs (aucune feature ajoutée).

use std::ffi::c_void;

type Handle = *mut c_void;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;

/// JOBOBJECT_EXTENDED_LIMIT_INFORMATION (144 octets en x64), seul `limit_flags` est utilisé.
#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    per_process_user_time: i64,
    per_job_user_time: i64,
    limit_flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
    io_counters: [u64; 6],
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, class: i32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn CloseHandle(h: Handle) -> i32;
}

/// Tant que la valeur vit, les processus assignés vivent ; à sa destruction (ou à la mort de
/// ForgeBar, même tué de force), tout l'arbre est tué.
pub struct KillJob(Handle);

impl KillJob {
    pub fn new() -> Option<KillJob> {
        // SAFETY: appel Win32 sans pointeur externe.
        let job = KillJob(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) });
        if job.0.is_null() {
            return None;
        }
        let info = ExtendedLimits { limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, ..Default::default() };
        // SAFETY: job valide ; structure #[repr(C)] conforme à l'API, taille exacte transmise.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                &info as *const _ as *const c_void,
                std::mem::size_of::<ExtendedLimits>() as u32,
            )
        };
        (ok != 0).then_some(job)
    }

    pub fn assign(&self, child: &std::process::Child) -> bool {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: job valide ; handle de processus valide tant que `child` vit.
        unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as Handle) != 0 }
    }
}

impl Drop for KillJob {
    fn drop(&mut self) {
        // SAFETY: handle créé par `new`, fermé une seule fois.
        unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    #[test]
    fn struct_matches_win32_layout() {
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION : 144 octets en x64, 112 en x86 (la release construit aussi i686).
        let attendu = if cfg!(target_pointer_width = "64") { 144 } else { 112 };
        assert_eq!(std::mem::size_of::<ExtendedLimits>(), attendu);
    }

    #[test]
    fn dropping_the_job_kills_the_child() {
        let mut child = Command::new("ping").args(["-n", "120", "127.0.0.1"]).stdout(Stdio::null()).spawn().expect("ping");
        let job = KillJob::new().expect("job");
        assert!(job.assign(&child));
        drop(job);
        let t = Instant::now();
        while child.try_wait().expect("état").is_none() {
            assert!(t.elapsed() < Duration::from_secs(5), "le fils a survécu au job");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

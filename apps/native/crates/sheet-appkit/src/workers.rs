use libc::qos_class_t::{QOS_CLASS_BACKGROUND, QOS_CLASS_USER_INTERACTIVE};

pub fn set_worker_qos(interactive: bool) {
    let qos = if interactive { QOS_CLASS_USER_INTERACTIVE } else { QOS_CLASS_BACKGROUND };
    let result = unsafe { libc::pthread_set_qos_class_self_np(qos, 0) };
    if result != 0 {
        eprintln!("Sheet could not set worker QoS ({}); using system scheduling.", std::io::Error::from_raw_os_error(result));
    }
}

#[cfg(target_arch = "aarch64")]
pub fn core_count(performance: bool) -> Option<usize> {
    let key = if performance { c"hw.perflevel0.physicalcpu" } else { c"hw.perflevel1.physicalcpu" };
    let mut count = 0u32;
    let mut len = size_of_val(&count);
    let rc = unsafe {
        libc::sysctlbyname(key.as_ptr(), (&raw mut count).cast(), &mut len, std::ptr::null_mut(), 0)
    };
    (rc == 0 && len == size_of_val(&count) && count > 0).then_some(count as usize)
}

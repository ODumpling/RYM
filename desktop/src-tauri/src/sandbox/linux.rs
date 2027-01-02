//! The sandbox of Linux: a filter that denies calls to the kernel.

use std::collections::BTreeMap;

use anyhow::Result;
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, sock_filter,
};

/// The network, other processes, and `io_uring`, which can do both without a call that is denied. Then
/// changes to files, and the controls of devices, without which a microphone or a camera is of no use.
const DENIED: &[libc::c_long] = &[
    libc::SYS_socket,
    libc::SYS_socketpair,
    libc::SYS_connect,
    libc::SYS_execve,
    libc::SYS_execveat,
    libc::SYS_ptrace,
    libc::SYS_process_vm_writev,
    libc::SYS_pidfd_getfd,
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_io_uring_setup,
    libc::SYS_ioctl,
    libc::SYS_truncate,
    libc::SYS_mkdirat,
    libc::SYS_mknodat,
    libc::SYS_unlinkat,
    libc::SYS_linkat,
    libc::SYS_symlinkat,
    libc::SYS_renameat,
    libc::SYS_renameat2,
    libc::SYS_fchmod,
    libc::SYS_fchmodat,
    libc::SYS_fchown,
    libc::SYS_fchownat,
    libc::SYS_utimensat,
    libc::SYS_setxattr,
    libc::SYS_lsetxattr,
    libc::SYS_fsetxattr,
    libc::SYS_removexattr,
    libc::SYS_lremovexattr,
    libc::SYS_fremovexattr,
];

/// Older names of the same.
#[cfg(target_arch = "x86_64")]
const DENIED_TOO: &[libc::c_long] = &[
    libc::SYS_fork,
    libc::SYS_vfork,
    libc::SYS_creat,
    libc::SYS_mkdir,
    libc::SYS_rmdir,
    libc::SYS_mknod,
    libc::SYS_unlink,
    libc::SYS_link,
    libc::SYS_symlink,
    libc::SYS_rename,
    libc::SYS_chmod,
    libc::SYS_chown,
    libc::SYS_lchown,
    libc::SYS_utime,
    libc::SYS_utimes,
    libc::SYS_futimesat,
];
#[cfg(not(target_arch = "x86_64"))]
const DENIED_TOO: &[libc::c_long] = &[];

/// Calls that hide their flags in memory, where a filter cannot look.
const UNREADABLE: &[libc::c_long] = &[libc::SYS_clone3, libc::SYS_openat2];

/// `fchmodat2` and all that is newer. The numbers of x32, a second set for the same calls, are higher.
const FIRST_UNKNOWN: u32 = 452;

pub fn enter() -> Result<()> {
    let is = |argument, mask: i32, value: i32| {
        let operator = SeccompCmpOp::MaskedEq(mask as u64);
        let condition =
            SeccompCondition::new(argument, SeccompCmpArgLen::Dword, operator, value as u64)?;
        SeccompRule::new(vec![condition])
    };
    // Any of these opens a file to change it.
    let writes = |flags| -> Result<Vec<_>> {
        Ok(vec![
            is(flags, libc::O_WRONLY, libc::O_WRONLY)?,
            is(flags, libc::O_RDWR, libc::O_RDWR)?,
            is(flags, libc::O_CREAT, libc::O_CREAT)?,
            is(flags, libc::O_TRUNC, libc::O_TRUNC)?,
        ])
    };
    let denied = DENIED.iter().chain(DENIED_TOO);
    let mut denied: BTreeMap<_, _> = denied.map(|call| (*call, Vec::new())).collect();
    // A new thread is fine, and a new process is not.
    denied.insert(libc::SYS_clone, vec![is(0, libc::CLONE_THREAD, 0)?]);
    denied.insert(libc::SYS_openat, writes(2)?);
    #[cfg(target_arch = "x86_64")]
    denied.insert(libc::SYS_open, writes(1)?);
    deny(denied, libc::EPERM)?;
    // As an old kernel answers. The C library then uses the calls that the filter can read.
    deny(
        UNREADABLE.iter().map(|call| (*call, Vec::new())).collect(),
        libc::ENOSYS,
    )?;
    Ok(seccompiler::apply_filter(&deny_unknown())?)
}

fn deny(calls: BTreeMap<libc::c_long, Vec<SeccompRule>>, error: i32) -> Result<()> {
    let filter: BpfProgram = SeccompFilter::new(
        calls,
        SeccompAction::Allow,
        SeccompAction::Errno(error as u32),
        std::env::consts::ARCH.try_into()?,
    )?
    .try_into()?;
    Ok(seccompiler::apply_filter(&filter)?)
}

/// By hand, because `seccompiler` compares no numbers of calls.
fn deny_unknown() -> [sock_filter; 4] {
    let instruction = |code: u32, skip_if, k| sock_filter {
        code: code as u16,
        jt: skip_if,
        jf: 0,
        k,
    };
    [
        // The number of the call is first in `seccomp_data`.
        instruction(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        instruction(
            libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K,
            1,
            FIRST_UNKNOWN,
        ),
        instruction(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        instruction(
            libc::BPF_RET,
            0,
            libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32,
        ),
    ]
}

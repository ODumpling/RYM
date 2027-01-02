//! The sandbox of Linux: seccomp takes away calls to the kernel, and Landlock takes away files.

use std::collections::BTreeMap;

use anyhow::Result;
use landlock::{ABI, AccessFs, PathBeneath, PathFd, Ruleset, RulesetAttr, RulesetCreatedAttr};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule,
};

/// The network, other processes, and `io_uring`, which can do both without a call that is denied.
const DENIED: &[libc::c_long] = &[
    libc::SYS_socket,
    libc::SYS_socketpair,
    libc::SYS_connect,
    libc::SYS_execve,
    libc::SYS_execveat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_fork,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_vfork,
    libc::SYS_ptrace,
    libc::SYS_process_vm_writev,
    libc::SYS_pidfd_getfd,
    libc::SYS_io_uring_setup,
];

pub fn enter() -> Result<()> {
    write_no_files()?;

    // A new thread is fine, and a new process is not.
    let is_process = SeccompCondition::new(
        0,
        SeccompCmpArgLen::Dword,
        SeccompCmpOp::MaskedEq(libc::CLONE_THREAD as u64),
        0,
    )?;
    let mut denied: BTreeMap<_, _> = DENIED.iter().map(|call| (*call, Vec::new())).collect();
    denied.insert(libc::SYS_clone, vec![SeccompRule::new(vec![is_process])?]);
    deny(denied, libc::EPERM)?;
    // It has its flags in memory, where seccomp cannot look. Without it, the C library uses `clone`.
    deny(
        BTreeMap::from([(libc::SYS_clone3, Vec::new())]),
        libc::ENOSYS,
    )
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

/// As far as this kernel can. That also denies the controls of devices, so a microphone or a camera is of
/// no use.
fn write_no_files() -> Result<()> {
    let writing = AccessFs::from_write(ABI::V5) | AccessFs::Execute;
    let rules = Ruleset::default().handle_access(writing)?.create()?;
    let nowhere = PathBeneath::new(PathFd::new("/dev/null")?, AccessFs::WriteFile);
    rules.add_rule(nowhere)?.restrict_self()?;
    Ok(())
}

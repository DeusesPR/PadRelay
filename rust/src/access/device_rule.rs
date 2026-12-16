//! Minimal cgroup v2 device rule for the selected physical controller.
//! Linux 5.7+ BPF_LINK_CREATE owns the attachment. Never use persistent
//! BPF_PROG_ATTACH, pin the program or edit another application's rules.
//! The kernel checks device opens, not the high-rate stream of HID reports.
use std::{
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

pub(super) type Node = (u32, u32);

// x86-64 UAPI prefixes from linux/bpf.h. Omitted tail fields are zero
// according to bpf(2). No program, instruction or flag comes from the peer.
const PROG_LOAD: u32 = 5;
const LINK_CREATE: u32 = 28;
const PROG_TYPE_CGROUP_DEVICE: u32 = 15;
const CGROUP_DEVICE: u32 = 6;
const CHAR_DEVICE: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct Instruction {
    op: u8,
    registers: u8,
    offset: i16,
    value: u32,
}
const _: () = assert!(size_of::<Instruction>() == 8);
const fn ins(op: u8, registers: u8, offset: i16, value: u32) -> Instruction {
    Instruction {
        op,
        registers,
        offset,
        value,
    }
}

const EXIT: Instruction = ins(0x95, 0, 0, 0);
fn rule(devices: &[Node]) -> Vec<Instruction> {
    // r1 = bpf_cgroup_dev_ctx { access_type, major, minor }. r0 is the
    // default allow result. Ignore block devices even with the same dev_t.
    let mut code = vec![
        ins(0xb7, 0, 0, 1),           // r0 = allow
        ins(0x61, 0x12, 0, 0),        // r2 = access_type
        ins(0x57, 2, 0, 0xffff),      // device type
        ins(0x15, 2, 1, CHAR_DEVICE), // skip exit for character devices
        EXIT,
    ];
    for &(major, minor) in devices {
        code.extend([
            ins(0x61, 0x12, 4, 0),  // r2 = major
            ins(0x55, 2, 4, major), // mismatch -> next device
            ins(0x61, 0x12, 8, 0),  // r2 = minor
            ins(0x55, 2, 2, minor), // mismatch -> next device
            ins(0xb7, 0, 0, 0),     // exact match -> deny
            EXIT,
        ]);
    }
    code.push(EXIT);
    code
}

#[repr(C)]
struct Program {
    kind: u32,
    count: u32,
    code: u64,
    license: u64,
    log_level: u32,
    log_size: u32,
    log_buf: u64,
    kernel_version: u32,
    flags: u32,
    name: [u8; 16],
    ifindex: u32,
    attach_type: u32,
}

#[repr(C)]
struct Link {
    program: u32,
    group: u32,
    attach_type: u32,
    flags: u32,
}

fn descriptor(cmd: u32, attr: *const libc::c_void, size: usize) -> io::Result<OwnedFd> {
    // SAFETY: both calls below use initialized repr(C) attributes. The
    // program and license are borrowed only for this synchronous call.
    let fd = unsafe { libc::syscall(libc::SYS_bpf, cmd, attr, size) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful load or link returns a fresh owned descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as _) })
}

pub(super) fn attach(group: &File, devices: &[Node]) -> io::Result<OwnedFd> {
    let code = rule(devices);
    let spec = Program {
        kind: PROG_TYPE_CGROUP_DEVICE,
        count: code.len() as u32,
        code: code.as_ptr() as u64,
        license: c"GPL".as_ptr() as u64,
        log_level: 0,
        log_size: 0,
        log_buf: 0,
        kernel_version: 0,
        flags: 0,
        name: *b"padrelay_input\0\0",
        ifindex: 0,
        attach_type: CGROUP_DEVICE,
    };
    let program = descriptor(PROG_LOAD, (&raw const spec).cast(), size_of::<Program>())?;
    let request = Link {
        program: program.as_raw_fd() as _,
        group: group.as_raw_fd() as _,
        attach_type: CGROUP_DEVICE,
        flags: 0,
    };
    descriptor(LINK_CREATE, (&raw const request).cast(), size_of::<Link>())
}

#[test]
fn rule_selects_exact_character_devices_only() {
    let program = rule(&[(242, 9), (13, 70)]);
    let allowed = |kind, major, minor| {
        let mut r = [0u32; 3];
        let mut ip = 0;
        loop {
            let i = program[ip];
            ip += 1;
            match i.op {
                0xb7 => r[0] = i.value,
                0x61 => r[2] = [kind, major, minor][i.offset as usize / 4],
                0x57 => r[2] &= i.value,
                0x15 if r[2] == i.value => ip += i.offset as usize,
                0x55 if r[2] != i.value => ip += i.offset as usize,
                0x15 | 0x55 => {}
                0x95 => break r[0] != 0,
                _ => panic!("unexpected device rule operation"),
            }
        }
    };
    for access in [2, 4, 6] {
        let ch = CHAR_DEVICE | access << 16;
        assert!(!allowed(ch, 242, 9));
        assert!(!allowed(ch, 13, 70));
        assert!(allowed(ch, 242, 70));
        assert!(allowed(ch, 13, 9));
        assert!(allowed(ch, 10, 223)); // uinput
        assert!(allowed(1 | access << 16, 242, 9));
    }
}

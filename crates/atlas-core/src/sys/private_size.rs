//! The bytes of a file that no copy-on-write clone shares: what deleting it gives back.

use std::path::Path;

/// APFS answers per file; `None` elsewhere or when it does not say.
#[cfg(target_os = "macos")]
pub fn private_size(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    // <sys/attr.h>, not in `libc`.
    const ATTR_CMNEXT_PRIVATESIZE: u32 = 0x8;
    const FSOPT_ATTR_CMN_EXTENDED: u32 = 0x20;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `attrlist` is plain old data.
    let mut want: libc::attrlist = unsafe { std::mem::zeroed() };
    want.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
    want.forkattr = ATTR_CMNEXT_PRIVATESIZE;
    // u32 length, then the i64.
    let mut reply = [0u8; 12];
    // SAFETY: `c` is NUL-terminated and both buffers live for the call, sized as passed.
    let ok = unsafe {
        libc::getattrlist(
            c.as_ptr(),
            (&raw mut want).cast(),
            reply.as_mut_ptr().cast(),
            reply.len(),
            libc::FSOPT_NOFOLLOW | FSOPT_ATTR_CMN_EXTENDED,
        )
    } == 0;
    ok.then(|| u64::from_ne_bytes(reply[4..].try_into().unwrap_or_default()))
}

#[cfg(not(target_os = "macos"))]
pub fn private_size(_: &Path) -> Option<u64> {
    None
}

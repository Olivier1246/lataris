//! Files and directories only this user can open: what mode 0600 (a file) and 0700 (a directory)
//! do on unix.
//!
//! Their DACL is protected, so nothing is inherited from the directory above, and has one entry:
//! full access for the user this process runs as (the SID of its token, also when it runs
//! elevated). A directory's entry is inherited by the files and directories made in it. Other
//! users, the Administrators group included, are not in the DACL; an administrator can still take
//! ownership of a file, as root can read any file on unix.
//!
//! The owner counts as much as the DACL: an owner may always rewrite the DACL, whatever it says.
//! [`restrict`] makes this user the owner as well, and [`is_owner_only`] and [`access`] accept as
//! owner only this user, the Administrators group (what a process run as administrator makes) and
//! `SYSTEM`, the accounts that can take ownership of anything anyway.

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::ptr;

use crate::sys::{Local, User, check, error, owned, wide_path};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_NONE_MAPPED, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetNamedSecurityInfoW, GetSecurityInfo, SE_FILE_OBJECT,
    SetNamedSecurityInfoW, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_FLAGS, ACL, ACL_REVISION, AddAccessAllowedAceEx, CONTAINER_INHERIT_ACE,
    DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetLengthSid, GetSecurityDescriptorControl,
    InitializeAcl, InitializeSecurityDescriptor, IsWellKnownSid, LookupAccountSidW,
    OBJECT_INHERIT_ACE, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR,
    SID_NAME_USE, SetSecurityDescriptorControl, SetSecurityDescriptorDacl, WinAuthenticatedUserSid,
    WinBuiltinAdministratorsSid, WinBuiltinUsersSid, WinCreatorOwnerRightsSid, WinCreatorOwnerSid,
    WinLocalSystemSid, WinWorldSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, CREATE_NEW, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileAttributeTagInfo, GetDriveTypeW, GetFileInformationByHandleEx,
    GetVolumeInformationW, GetVolumePathNameW, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
};

/// `SECURITY_DESCRIPTOR_REVISION` (in `Win32_System_SystemServices`, not worth the feature).
const SD_REVISION: u32 = 1;
/// `ACCESS_ALLOWED_ACE_TYPE`, as `ACE_HEADER::AceType` holds it.
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
/// `INHERIT_ONLY_ACE`, in `ACE_HEADER::AceFlags`: the entry is for what is made inside a directory,
/// not for the directory itself.
const INHERIT_ONLY_ACE: u8 = 0x08;
/// `ACCESS_ALLOWED_CALLBACK_ACE_TYPE`: an allowing entry with a condition, laid out as
/// `ACCESS_ALLOWED_ACE` up to its SID. Its condition is not weighed: it counts as allowing.
const ACCESS_ALLOWED_CALLBACK_ACE_TYPE: u8 = 9;
/// What reading the file's data takes: `FILE_READ_DATA`, and the generic rights that include it
/// (`GENERIC_READ`, `GENERIC_ALL`; the system maps them to the specific ones when it stores an
/// entry, so they are rarely seen here).
const READ_RIGHTS: u32 = 0x0000_0001 | 0x8000_0000 | 0x1000_0000;
/// What changing a file, or what is in a directory, takes: `FILE_WRITE_DATA` (a directory:
/// `FILE_ADD_FILE`), `FILE_APPEND_DATA` (`FILE_ADD_SUBDIRECTORY`), `FILE_DELETE_CHILD`, `DELETE`,
/// `WRITE_DAC`, `WRITE_OWNER`, and the generic rights that include them (`GENERIC_WRITE`,
/// `GENERIC_ALL`). Attributes and extended attributes are left out: they change no contents.
const WRITE_RIGHTS: u32 = 0x0000_0002
    | 0x0000_0004
    | 0x0000_0040
    | 0x0001_0000
    | 0x0004_0000
    | 0x0008_0000
    | 0x4000_0000
    | 0x1000_0000;
/// `FILE_PERSISTENT_ACLS` (in `Win32_System_SystemServices`, not worth the feature): the file
/// system keeps ACLs. FAT and exFAT do not.
const FILE_PERSISTENT_ACLS: u32 = 0x0000_0008;
/// `DRIVE_REMOTE` (in `Win32_System_WindowsProgramming`): a network drive.
const DRIVE_REMOTE: u32 = 4;
/// The reparse points that are links: `IO_REPARSE_TAG_MOUNT_POINT` (a junction) and
/// `IO_REPARSE_TAG_SYMLINK` (in `Win32_System_SystemServices`). Others, such as `OneDrive`'s
/// placeholders or deduplicated files, keep their data where they are and are not links.
const LINK_TAGS: [u32; 2] = [0xA000_0003, 0xA000_000C];

/// The owner-only DACL, and a security descriptor holding it for `CreateFileW`.
struct OwnerOnly {
    /// The ACL, 4-byte aligned as an ACL must be. Its heap buffer does not move when `self` does.
    acl: Vec<u32>,
    /// Boxed so its address stays put; it points to `acl`.
    sd: Box<SECURITY_DESCRIPTOR>,
}

impl OwnerOnly {
    /// The DACL for a file, or (`dir`) for a directory, whose entry its contents inherit.
    fn new(dir: bool) -> io::Result<Self> {
        let user = User::current()?;
        let sid = user.sid();
        // SAFETY: `sid` is the valid SID of `user`, which lives to the end of this function.
        let sid_len = unsafe { GetLengthSid(sid) };
        // An ACL header, then one ACCESS_ALLOWED_ACE whose last field is the SID's first 4 bytes.
        let len = size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>()
            + usize::try_from(sid_len).map_err(io::Error::other)?;
        let mut acl = vec![0u32; len.div_ceil(4)];
        let acl_bytes = u32::try_from(acl.len() * 4).map_err(io::Error::other)?;
        let pacl = acl.as_mut_ptr().cast::<ACL>();
        // SAFETY: `pacl` points to `acl_bytes` writable bytes, 4-byte aligned.
        check(unsafe { InitializeAcl(pacl, acl_bytes, ACL_REVISION) })?;
        let flags: ACE_FLAGS = if dir {
            OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
        } else {
            0
        };
        // SAFETY: the ACL was sized for exactly this one entry; `sid` is valid (above).
        check(unsafe { AddAccessAllowedAceEx(pacl, ACL_REVISION, flags, FILE_ALL_ACCESS, sid) })?;
        let mut sd = Box::new(SECURITY_DESCRIPTOR::default());
        let psd: PSECURITY_DESCRIPTOR = (&raw mut *sd).cast();
        // SAFETY: `psd` points to a writable, aligned SECURITY_DESCRIPTOR.
        check(unsafe { InitializeSecurityDescriptor(psd, SD_REVISION) })?;
        // SAFETY: `psd` was initialised above. The descriptor keeps a pointer to the ACL, whose
        // buffer lives (and stays put) as long as the descriptor: both are fields of `Self`.
        check(unsafe { SetSecurityDescriptorDacl(psd, 1, pacl, 0) })?;
        // SAFETY: as above; marks the DACL protected (no inherited entries).
        check(unsafe { SetSecurityDescriptorControl(psd, SE_DACL_PROTECTED, SE_DACL_PROTECTED) })?;
        Ok(Self { acl, sd })
    }

    fn acl(&self) -> *const ACL {
        self.acl.as_ptr().cast()
    }

    fn descriptor(&mut self) -> PSECURITY_DESCRIPTOR {
        (&raw mut *self.sd).cast()
    }
}

/// How [`create_file`] treats an existing file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Create {
    /// Fail if it exists (`create_new`), with [`io::ErrorKind::AlreadyExists`].
    New,
    /// Empty it and make it owner-only too (`create` and `truncate`).
    Truncate,
}

/// Open `path` for writing as a file only this user can open: as `OpenOptions` with `.write(true)`,
/// `.mode(0o600)` and `.create_new(true)` ([`Create::New`]) or `.create(true).truncate(true)`
/// ([`Create::Truncate`]). A new file gets the owner-only DACL as it is created, so there is no
/// moment when another user could open it.
pub fn create_file(path: &Path, how: Create) -> io::Result<File> {
    let mut owner_only = OwnerOnly::new(false)?;
    let name = wide_path(path)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).map_err(io::Error::other)?,
        lpSecurityDescriptor: owner_only.descriptor(),
        bInheritHandle: 0,
    };
    let disposition = match how {
        Create::New => CREATE_NEW,
        Create::Truncate => CREATE_ALWAYS,
    };
    // SAFETY: `name` is NUL-terminated; `attributes` and the descriptor and DACL it points to
    // live until the call returns; no template file.
    let h = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE | WRITE_DAC,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &raw const attributes,
            disposition,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // CREATE_ALWAYS on an existing file succeeds with ERROR_ALREADY_EXISTS, and ignores the
    // security attributes: set the DACL on it as well.
    let existed = how == Create::Truncate
        && io::Error::last_os_error().raw_os_error() == i32::try_from(ERROR_ALREADY_EXISTS).ok();
    let handle = owned(h);
    if existed {
        let raw = std::os::windows::io::AsRawHandle::as_raw_handle(&handle);
        // SAFETY: `raw` is open with WRITE_DAC; the DACL lives in `owner_only`.
        let e = unsafe {
            SetSecurityInfo(
                raw,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                owner_only.acl(),
                ptr::null(),
            )
        };
        if e != 0 {
            return Err(error(e));
        }
    }
    Ok(File::from(handle))
}

/// Give the existing file or directory `path` the owner-only DACL (a directory's is inherited by
/// what is made in it, and is passed on to what is already there), and make this user its owner.
///
/// The owner is set after the DACL, which grants this user `WRITE_OWNER`, and only as far as the
/// file system allows: one that keeps no owner, or a network share that refuses it, keeps the one
/// it has. [`access`] is the check of who owns it.
pub fn restrict(path: &Path) -> io::Result<()> {
    let dir = fs::metadata(path)?.is_dir();
    let owner_only = OwnerOnly::new(dir)?;
    let name = wide_path(path)?;
    // SAFETY: `name` is NUL-terminated; the DACL lives in `owner_only`; no owner, group or SACL.
    let e = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            owner_only.acl(),
            ptr::null(),
        )
    };
    if e != 0 {
        return Err(error(e));
    }
    let me = User::current()?;
    // SAFETY: `name` is NUL-terminated; `me`'s SID lives to the end of the call; the owner only.
    // Its result is not needed (above).
    unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            me.sid(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
        )
    };
    Ok(())
}

/// Create `path` and the directories above it, as `fs::create_dir_all`; when `path` itself is
/// made here it gets the owner-only DACL and this user as its owner ([`restrict`]), as `DirBuilder`
/// with `.mode(0o700)` would make it. An existing directory is left as it is. The directories made
/// above it inherit from theirs.
pub fn create_dir_all(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(path)?;
    restrict(path)
}

/// A file's security descriptor as `GetNamedSecurityInfoW` returns it, with its owner and DACL
/// (each null when not asked for, or when it has none) pointing into it.
struct Security {
    sd: Local,
    owner: PSID,
    dacl: *mut ACL,
}

impl Security {
    /// The owner and the DACL of `path`.
    fn of(path: &Path) -> io::Result<Self> {
        let name = wide_path(path)?;
        let mut owner: PSID = ptr::null_mut();
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `name` is NUL-terminated. On success the call allocates `sd` (freed by `Local`)
        // and points `owner` and `dacl` into it.
        let e = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &raw mut owner,
                ptr::null_mut(),
                &raw mut dacl,
                ptr::null_mut(),
                &raw mut sd,
            )
        };
        if e != 0 {
            return Err(error(e));
        }
        Ok(Self {
            sd: Local(sd),
            owner,
            dacl,
        })
    }

    /// Whether its owner is one [`is_owner_only`] and [`access`] accept: `me`, the Administrators
    /// group or `SYSTEM`.
    fn trusted_owner(&self, me: &User) -> bool {
        !self.owner.is_null() && trusted(self.owner, me)
    }
}

/// Whether `sid` is `me`, the Administrators group or `SYSTEM`.
fn trusted(sid: PSID, me: &User) -> bool {
    // SAFETY: both SIDs are valid during the calls (the callers keep what holds them alive).
    unsafe {
        EqualSid(sid, me.sid()) != 0
            || IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0
            || IsWellKnownSid(sid, WinLocalSystemSid) != 0
    }
}

/// What this computer knows of an account's SID.
enum Lookup {
    /// Its name, `DOMAIN\name`.
    Known(String),
    /// No account here has it (`ERROR_NONE_MAPPED`): a deleted account, or one of an earlier
    /// Windows installation or of another computer.
    NoneMapped,
    /// The name could not be found out (a domain that does not answer, …): counted as a live
    /// account.
    Failed,
}

fn lookup(sid: PSID) -> Lookup {
    let failed = || {
        if io::Error::last_os_error().raw_os_error() == i32::try_from(ERROR_NONE_MAPPED).ok() {
            Lookup::NoneMapped
        } else {
            Lookup::Failed
        }
    };
    let (mut n, mut d) = (0u32, 0u32);
    let mut kind: SID_NAME_USE = 0;
    // SAFETY: with no buffers the call only writes the lengths it needs (and fails with
    // ERROR_INSUFFICIENT_BUFFER, which is expected); `sid` is valid during the call.
    unsafe {
        LookupAccountSidW(
            ptr::null(),
            sid,
            ptr::null_mut(),
            &raw mut n,
            ptr::null_mut(),
            &raw mut d,
            &raw mut kind,
        )
    };
    if n == 0 {
        return failed();
    }
    let mut name = vec![0u16; n as usize];
    let mut domain = vec![0u16; d.max(1) as usize];
    // SAFETY: the buffers hold the lengths just asked for; `sid` is valid during the call.
    let ok = unsafe {
        LookupAccountSidW(
            ptr::null(),
            sid,
            name.as_mut_ptr(),
            &raw mut n,
            domain.as_mut_ptr(),
            &raw mut d,
            &raw mut kind,
        )
    };
    if ok == 0 {
        return failed();
    }
    // On success the lengths are without the terminating NUL.
    name.truncate(n as usize);
    domain.truncate(d as usize);
    let name = String::from_utf16_lossy(&name);
    Lookup::Known(if domain.is_empty() {
        name
    } else {
        format!("{}\\{name}", String::from_utf16_lossy(&domain))
    })
}

/// `sid` as text, `S-1-5-21-…`.
fn sid_text(sid: PSID) -> String {
    let mut text: windows_sys::core::PWSTR = ptr::null_mut();
    // SAFETY: `sid` is valid; on success the call allocates the string (freed by `Local`).
    if unsafe { ConvertSidToStringSidW(sid, &raw mut text) } == 0 {
        return "an unknown account".to_owned();
    }
    let held = Local(text.cast());
    let mut len = 0;
    // SAFETY: the string is NUL-terminated and lives in `held` while it is read.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: as above; `len` units are before the NUL.
    let out = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    drop(held);
    out
}

/// The account `sid` names, as `DOMAIN\name`, or the SID as text (`S-1-5-21-…`) when this
/// computer does not know it (a deleted account, another computer's).
fn account(sid: PSID) -> String {
    match lookup(sid) {
        Lookup::Known(name) => name,
        Lookup::NoneMapped | Lookup::Failed => sid_text(sid),
    }
}

/// What [`access`] needs to know of the volume a path is on.
struct Volume {
    /// Its file system keeps ACLs (NTFS, `ReFS` and the shares of most servers do; FAT and exFAT
    /// do not).
    acls: bool,
    /// A network drive: a mapped letter, or a `\\server\share` path.
    remote: bool,
}

impl Volume {
    fn of(path: &Path) -> io::Result<Self> {
        let name = wide_path(path)?;
        // The volume's root is never longer than the path itself, with a backslash added.
        let mut root = vec![0u16; name.len() + 2];
        let len = u32::try_from(root.len()).map_err(io::Error::other)?;
        // SAFETY: `name` is NUL-terminated; `root` holds `len` writable units.
        check(unsafe { GetVolumePathNameW(name.as_ptr(), root.as_mut_ptr(), len) })?;
        let mut flags = 0u32;
        // SAFETY: `root` is the NUL-terminated root just written; only the flags are asked for.
        check(unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut flags,
                ptr::null_mut(),
                0,
            )
        })?;
        let text = String::from_utf16_lossy(&root);
        let unc = (text.starts_with(r"\\") && !text.starts_with(r"\\?\"))
            || text.starts_with(r"\\?\UNC\");
        // SAFETY: `root` is NUL-terminated.
        let remote = unc || unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE;
        Ok(Self {
            acls: flags & FILE_PERSISTENT_ACLS != 0,
            remote,
        })
    }
}

/// When `path` itself is a link (a junction or a symbolic link, opened as the link, not
/// followed), the account that owns the link if it is not `me`, the Administrators or `SYSTEM`.
/// `None` for anything else, other reparse points included (the placeholders of `OneDrive`).
fn foreign_link(path: &Path, me: &User) -> io::Result<Option<String>> {
    let name = wide_path(path)?;
    // SAFETY: `name` is NUL-terminated; no security attributes or template; the handle is owned
    // below.
    let h = unsafe {
        CreateFileW(
            name.as_ptr(),
            READ_CONTROL | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let handle = owned(h);
    let raw = std::os::windows::io::AsRawHandle::as_raw_handle(&handle);
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    let size = u32::try_from(size_of::<FILE_ATTRIBUTE_TAG_INFO>()).map_err(io::Error::other)?;
    // SAFETY: `raw` is open; `info` is a writable FILE_ATTRIBUTE_TAG_INFO of `size` bytes.
    check(unsafe {
        GetFileInformationByHandleEx(raw, FileAttributeTagInfo, (&raw mut info).cast(), size)
    })?;
    if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
        || !LINK_TAGS.contains(&info.ReparseTag)
    {
        return Ok(None);
    }
    let mut owner: PSID = ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `raw` is open with READ_CONTROL; on success the call allocates `sd` (freed by
    // `Local`) and points `owner` into it.
    let e = unsafe {
        GetSecurityInfo(
            raw,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut sd,
        )
    };
    if e != 0 {
        return Err(error(e));
    }
    let sd = Local(sd);
    let who = if owner.is_null() {
        Some("no owner".to_owned())
    } else if trusted(owner, me) {
        None
    } else {
        Some(account(owner))
    };
    drop(sd);
    Ok(who)
}

/// Whether `path`'s DACL is the owner-only one: protected, with a single entry that allows this
/// user full access; and its owner is this user, the Administrators or `SYSTEM` (any other owner
/// could rewrite the DACL). For tests and checks.
pub fn is_owner_only(path: &Path) -> io::Result<bool> {
    let sec = Security::of(path)?;
    let me = User::current()?;
    let dacl = sec.dacl;
    let (mut control, mut revision) = (0u16, 0u32);
    // SAFETY: `sec.sd.0` is the descriptor just returned.
    check(unsafe { GetSecurityDescriptorControl(sec.sd.0, &raw mut control, &raw mut revision) })?;
    // SAFETY: a non-null `dacl` points into `sec`, alive here.
    if control & SE_DACL_PROTECTED == 0 || dacl.is_null() || unsafe { (*dacl).AceCount } != 1 {
        return Ok(false);
    }
    if !sec.trusted_owner(&me) {
        return Ok(false);
    }
    let mut ace: *mut core::ffi::c_void = ptr::null_mut();
    // SAFETY: entry 0 exists (AceCount is 1); the pointer written points into `sec`.
    check(unsafe { GetAce(dacl, 0, &raw mut ace) })?;
    let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
    // SAFETY: every entry starts with an ACE_HEADER; this one is inside `sec`.
    let header = unsafe { (*ace).Header };
    if header.AceType != ACCESS_ALLOWED_ACE_TYPE {
        return Ok(false);
    }
    // SAFETY: an ACCESS_ALLOWED_ACE: the mask, then the SID from `SidStart` on.
    let mask = unsafe { (*ace).Mask };
    // SAFETY: as above; only the field's address is taken.
    let sid: PSID = unsafe { (&raw mut (*ace).SidStart).cast() };
    // SAFETY: both SIDs are valid during the call (`sec` and `me` are alive).
    let same = unsafe { EqualSid(sid, me.sid()) } != 0;
    drop(sec);
    Ok(same && mask & FILE_ALL_ACCESS == FILE_ALL_ACCESS)
}

/// Whether an entry of `sec`'s DACL lets `Everyone`, `Authenticated Users` or the `Users` group
/// change it (no DACL at all lets everyone): the group's name.
fn broad_writer(sec: &Security) -> io::Result<Option<String>> {
    if sec.dacl.is_null() {
        return Ok(Some("Everyone".to_owned()));
    }
    // SAFETY: a non-null DACL points into `sec`, alive here.
    let count = unsafe { (*sec.dacl).AceCount };
    for i in 0..u32::from(count) {
        let mut ace: *mut core::ffi::c_void = ptr::null_mut();
        // SAFETY: `i` is below the entry count; the pointer written points into `sec`.
        check(unsafe { GetAce(sec.dacl, i, &raw mut ace) })?;
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        // SAFETY: every entry starts with an ACE_HEADER; this one is inside `sec`.
        let header = unsafe { (*ace).Header };
        let allows = matches!(
            header.AceType,
            ACCESS_ALLOWED_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_ACE_TYPE
        );
        if !allows || header.AceFlags & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        // SAFETY: both types are laid out as ACCESS_ALLOWED_ACE: the mask, then the SID.
        let mask = unsafe { (*ace).Mask };
        // SAFETY: as above; only the field's address is taken.
        let sid: PSID = unsafe { (&raw mut (*ace).SidStart).cast() };
        let broad = [WinWorldSid, WinAuthenticatedUserSid, WinBuiltinUsersSid]
            .into_iter()
            // SAFETY: `sid` is a valid SID inside `sec`, alive during the call.
            .any(|kind| unsafe { IsWellKnownSid(sid, kind) } != 0);
        if broad && mask & WRITE_RIGHTS != 0 {
            return Ok(Some(account(sid)));
        }
    }
    Ok(None)
}

/// Who besides this user may change, or read, a file or directory: what [`access`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// Its owner is this user, the Administrators or `SYSTEM`, and no entry that applies to it
    /// lets any other account change it (nor, when asked, read it).
    Private,
    /// Its owner is another account (its name): an owner can change who may open it at any time.
    OtherOwner(String),
    /// It is a link (a junction or a symbolic link) that another account (its name) owns: that
    /// account can point it elsewhere at any time.
    ForeignLink(String),
    /// On a network drive, its owner is another account (its name, or its SID): the server
    /// decides who may open it, and the accounts it names need not be this computer's. Judged no
    /// further, but for entries that let everyone change it.
    NetworkOwner(String),
    /// Its owner is a SID no account of this computer has (its text: a deleted account, or one of
    /// an earlier Windows installation, as on a drive brought over), and no entry lets a live
    /// account other than this user, the Administrators or `SYSTEM` change it.
    UnknownOwner(String),
    /// An entry lets another account (its name) change it.
    OthersMayWrite(String),
    /// An entry lets another account (its name) read it.
    OthersMayRead(String),
    /// Its file system keeps no ACLs (FAT, exFAT): every account of the computer may open
    /// everything on it, and nothing can be made private there.
    NoAcls,
}

/// Who besides this user may change `path` (and, with `read`, read it), for a check of a folder
/// another account of the computer could have prepared:
/// - on a drive without ACLs: [`Access::NoAcls`];
/// - `path` itself opened as a link (not followed), on any drive: a junction or symbolic link
///   owned by another account is [`Access::ForeignLink`];
/// - its owner (only this user, the Administrators and `SYSTEM` are trusted): another account is
///   [`Access::OtherOwner`], or on a network drive [`Access::NetworkOwner`], unless an entry lets
///   `Everyone`, `Authenticated Users` or `Users` change it (then refused all the same); a SID no
///   account here has is judged by the entries of live accounts ([`Access::UnknownOwner`]);
/// - each entry of its DACL that applies to `path` itself (not the inherit-only ones) and allows
///   another account to write ([`WRITE_RIGHTS`]) or read. No DACL at all allows everyone
///   everything. `Deny` entries are not weighed, nor an allowing entry's condition. `CREATOR
///   OWNER` and `OWNER RIGHTS` stand for the owner, already checked.
pub fn access(path: &Path, read: bool) -> io::Result<Access> {
    let volume = Volume::of(path)?;
    if !volume.acls {
        return Ok(Access::NoAcls);
    }
    let me = User::current()?;
    if let Some(who) = foreign_link(path, &me)? {
        return Ok(Access::ForeignLink(who));
    }
    let sec = Security::of(path)?;
    let mut unknown_owner = None;
    if !sec.trusted_owner(&me) {
        if sec.owner.is_null() {
            return Ok(Access::OtherOwner("no owner".to_owned()));
        }
        let network = |who: String| -> io::Result<Access> {
            // The server decides, but an entry that lets everyone change it is refused all the same.
            Ok(match broad_writer(&sec)? {
                Some(group) => Access::OtherOwner(format!(
                    "{who}, on a network drive where {group} may change it"
                )),
                None => Access::NetworkOwner(who),
            })
        };
        match lookup(sec.owner) {
            Lookup::NoneMapped => unknown_owner = Some(sid_text(sec.owner)),
            Lookup::Known(who) if volume.remote => return network(who),
            Lookup::Known(who) => return Ok(Access::OtherOwner(who)),
            Lookup::Failed if volume.remote => return network(sid_text(sec.owner)),
            Lookup::Failed => return Ok(Access::OtherOwner(sid_text(sec.owner))),
        }
    }
    let unknown_and = |who: &str| {
        Access::OtherOwner(format!(
            "{}, an account this computer does not know, and {who} may change it",
            unknown_owner.as_deref().unwrap_or("")
        ))
    };
    if sec.dacl.is_null() {
        return Ok(if unknown_owner.is_some() {
            unknown_and("everyone")
        } else {
            Access::OthersMayWrite("Everyone".to_owned())
        });
    }
    let mut readers = None;
    // SAFETY: a non-null DACL points into `sec`, alive here.
    let count = unsafe { (*sec.dacl).AceCount };
    for i in 0..u32::from(count) {
        let mut ace: *mut core::ffi::c_void = ptr::null_mut();
        // SAFETY: `i` is below the entry count; the pointer written points into `sec`.
        check(unsafe { GetAce(sec.dacl, i, &raw mut ace) })?;
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        // SAFETY: every entry starts with an ACE_HEADER; this one is inside `sec`.
        let header = unsafe { (*ace).Header };
        let allows = matches!(
            header.AceType,
            ACCESS_ALLOWED_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_ACE_TYPE
        );
        if !allows || header.AceFlags & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        // SAFETY: both types are laid out as ACCESS_ALLOWED_ACE: the mask, then the SID.
        let mask = unsafe { (*ace).Mask };
        // SAFETY: as above; only the field's address is taken.
        let sid: PSID = unsafe { (&raw mut (*ace).SidStart).cast() };
        let owner_alias = [WinCreatorOwnerSid, WinCreatorOwnerRightsSid]
            .into_iter()
            // SAFETY: `sid` is a valid SID inside `sec`, alive during the call.
            .any(|kind| unsafe { IsWellKnownSid(sid, kind) } != 0);
        if owner_alias || trusted(sid, &me) {
            continue;
        }
        let who = match lookup(sid) {
            Lookup::Known(name) => name,
            // With an owner no account here has, the entries of such accounts go with it.
            Lookup::NoneMapped if unknown_owner.is_some() => continue,
            Lookup::NoneMapped | Lookup::Failed => sid_text(sid),
        };
        if mask & WRITE_RIGHTS != 0 {
            return Ok(if unknown_owner.is_some() {
                unknown_and(&who)
            } else {
                Access::OthersMayWrite(who)
            });
        }
        if read && mask & READ_RIGHTS != 0 && readers.is_none() {
            readers = Some(who);
        }
    }
    drop(sec);
    Ok(match (unknown_owner, readers) {
        (Some(sid), _) => Access::UnknownOwner(sid),
        (None, Some(who)) => Access::OthersMayRead(who),
        (None, None) => Access::Private,
    })
}

/// Whether `path`'s DACL lets users other than its owner read its contents: no DACL at all (which
/// grants everyone everything), or an entry that allows `Everyone`, `Authenticated Users` or the
/// `Users` group to read. What a file inherits in the user's own profile does not (only the user,
/// `SYSTEM` and the Administrators are on it); what is made under `C:\ProgramData` does. `Deny`
/// entries are not weighed. For the start-up warning about a configuration file that holds a
/// password.
pub fn readable_by_others(path: &Path) -> io::Result<bool> {
    let name = wide_path(path)?;
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `name` is NUL-terminated. On success the call allocates `sd` (freed by `Local`) and
    // points `dacl` into it.
    let e = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut dacl,
            ptr::null_mut(),
            &raw mut sd,
        )
    };
    if e != 0 {
        return Err(error(e));
    }
    let sd = Local(sd);
    if dacl.is_null() {
        return Ok(true);
    }
    // SAFETY: a non-null `dacl` points into `sd`, alive here.
    let count = unsafe { (*dacl).AceCount };
    for i in 0..u32::from(count) {
        let mut ace: *mut core::ffi::c_void = ptr::null_mut();
        // SAFETY: `i` is below the entry count; the pointer written points into `sd`.
        check(unsafe { GetAce(dacl, i, &raw mut ace) })?;
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        // SAFETY: every entry starts with an ACE_HEADER; this one is inside `sd`.
        let header = unsafe { (*ace).Header };
        if header.AceType != ACCESS_ALLOWED_ACE_TYPE || header.AceFlags & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        // SAFETY: an ACCESS_ALLOWED_ACE: the mask, then the SID from `SidStart` on.
        let mask = unsafe { (*ace).Mask };
        if mask & READ_RIGHTS == 0 {
            continue;
        }
        // SAFETY: as above; only the field's address is taken.
        let sid: PSID = unsafe { (&raw mut (*ace).SidStart).cast() };
        let everyone = [WinWorldSid, WinAuthenticatedUserSid, WinBuiltinUsersSid]
            .into_iter()
            // SAFETY: `sid` is a valid SID inside `sd`, alive during the call.
            .any(|kind| unsafe { IsWellKnownSid(sid, kind) } != 0);
        if everyone {
            drop(sd);
            return Ok(true);
        }
    }
    drop(sd);
    Ok(false)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::io::Write;

    #[test]
    fn a_new_file_is_owner_only_and_not_made_twice() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("secret");
        let mut f = create_file(&p, Create::New).unwrap();
        f.write_all(b"x").unwrap();
        drop(f);
        assert!(is_owner_only(&p).unwrap());
        let e = create_file(&p, Create::New).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&p).unwrap(), b"x");
    }

    #[test]
    fn truncating_an_existing_file_makes_it_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("old");
        fs::write(&p, b"old contents").unwrap();
        assert!(!is_owner_only(&p).unwrap(), "a plain file inherits");
        let mut f = create_file(&p, Create::Truncate).unwrap();
        f.write_all(b"new").unwrap();
        drop(f);
        assert_eq!(fs::read(&p).unwrap(), b"new");
        assert!(is_owner_only(&p).unwrap());
    }

    #[test]
    fn a_private_directory_passes_its_dacl_on() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("a").join("b");
        create_dir_all(&d).unwrap();
        assert!(is_owner_only(&d).unwrap());
        fs::write(d.join("f"), b"").unwrap();
        // Inherited, so not protected: but its one entry is this user's.
        assert!(!is_owner_only(&d.join("f")).unwrap());
        restrict(&d.join("f")).unwrap();
        assert!(is_owner_only(&d.join("f")).unwrap());
    }

    /// `icacls path /grant *S-1-1-0:R`: Everyone may read it.
    fn grant_everyone_read(path: &Path) {
        let status = std::process::Command::new("icacls")
            .arg(path)
            .args(["/grant", "*S-1-1-0:R"])
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
    }

    #[test]
    fn only_a_dacl_that_lets_everyone_or_users_read_counts_as_readable_by_others() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config");
        drop(create_file(&p, Create::New).unwrap());
        assert!(
            !readable_by_others(&p).unwrap(),
            "an owner-only file is not readable by others"
        );
        grant_everyone_read(&p);
        assert!(readable_by_others(&p).unwrap(), "Everyone may read it now");
        restrict(&p).unwrap();
        assert!(!readable_by_others(&p).unwrap(), "and not once restricted");
        assert!(readable_by_others(&dir.path().join("missing")).is_err());
    }

    /// Whether `path`'s owner is this user.
    fn owned_by_me(path: &Path) -> bool {
        let sec = Security::of(path).unwrap();
        let me = User::current().unwrap();
        // SAFETY: both SIDs are valid during the call (`sec` and `me` are alive).
        !sec.owner.is_null() && unsafe { EqualSid(sec.owner, me.sid()) } != 0
    }

    fn run(program: &str, args: &[&str]) -> std::process::Output {
        let out = std::process::Command::new(program)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{program} {args:?}: {out:?}");
        out
    }

    /// A second local account, for what another account's files are; deleted on drop. `net user
    /// /add` needs an administrator, as the CI runner is: elsewhere the test is skipped (`None`), on
    /// CI (`CI` set) it fails.
    struct OtherAccount(String);

    impl OtherAccount {
        fn new(tag: &str) -> Option<Self> {
            let name = format!("ltr{tag}{}", std::process::id() % 100_000);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos();
            // At most 14 characters: `net` asks about a longer one, and nobody answers.
            let password = format!("Lt-{nanos:08x}x9");
            let out = std::process::Command::new("net")
                .args(["user", &name, &password, "/add"])
                .output()
                .unwrap();
            if !out.status.success() {
                assert!(
                    std::env::var_os("CI").is_none(),
                    "net user /add failed: {out:?}"
                );
                return None;
            }
            Some(Self(name))
        }

        /// Make the account the owner of `path`, with full access to it (as its own files are).
        fn plant(&self, path: &Path) {
            let p = path.to_str().unwrap();
            run("icacls", &[p, "/grant", &format!("{}:F", self.0)]);
            run("icacls", &[p, "/setowner", &self.0]);
        }
    }

    impl Drop for OtherAccount {
        fn drop(&mut self) {
            let _ = std::process::Command::new("net")
                .args(["user", &self.0, "/delete"])
                .output();
        }
    }

    #[test]
    fn restrict_makes_this_user_the_owner() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("d");
        fs::create_dir(&d).unwrap();
        // Run as administrator (the CI runner), a new directory belongs to the Administrators.
        restrict(&d).unwrap();
        assert!(owned_by_me(&d));
        assert!(is_owner_only(&d).unwrap());
        assert_eq!(access(&d, true).unwrap(), Access::Private);
        let made = dir.path().join("made");
        create_dir_all(&made).unwrap();
        assert!(owned_by_me(&made));
    }

    #[test]
    fn access_names_who_else_may_change_or_read() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("d");
        fs::create_dir(&d).unwrap();
        restrict(&d).unwrap();
        assert_eq!(access(&d, true).unwrap(), Access::Private);
        grant_everyone_read(&d);
        assert!(
            matches!(access(&d, true).unwrap(), Access::OthersMayRead(_)),
            "Everyone may read it"
        );
        assert_eq!(access(&d, false).unwrap(), Access::Private);
        let p = d.to_str().unwrap();
        run("icacls", &[p, "/grant", "*S-1-5-11:M"]);
        assert!(
            matches!(access(&d, false).unwrap(), Access::OthersMayWrite(_)),
            "Authenticated Users may change it"
        );
        restrict(&d).unwrap();
        assert_eq!(
            access(&d, true).unwrap(),
            Access::Private,
            "restricted again"
        );
        assert!(access(&dir.path().join("missing"), false).is_err());
    }

    #[test]
    fn what_another_account_owns_is_neither_private_nor_owner_only() {
        let Some(other) = OtherAccount::new("own") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("planted");
        fs::create_dir(&d).unwrap();
        restrict(&d).unwrap();
        assert!(is_owner_only(&d).unwrap());
        other.plant(&d);
        match access(&d, false).unwrap() {
            Access::OtherOwner(who) => assert!(who.ends_with(&other.0), "{who}"),
            a => panic!("{a:?}"),
        }
        // Its DACL alone would pass: the owner makes it not owner-only.
        run("icacls", &[d.to_str().unwrap(), "/remove:g", &other.0]);
        assert!(!is_owner_only(&d).unwrap());
        // An administrator (the runner) may restrict it, which makes it this user's again.
        restrict(&d).unwrap();
        assert!(owned_by_me(&d));
        assert_eq!(access(&d, false).unwrap(), Access::Private);
    }

    #[test]
    fn an_owner_no_account_here_has_counts_only_with_no_live_writer() {
        let Some(gone) = OtherAccount::new("old") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("restored");
        fs::create_dir(&d).unwrap();
        restrict(&d).unwrap();
        let p = d.to_str().unwrap();
        // A folder from an earlier Windows installation: its owner, with an entry of its own, is nobody here any
        // more. (icacls takes no SID without an account, so the account is there first and then deleted.)
        gone.plant(&d);
        assert!(matches!(access(&d, true).unwrap(), Access::OtherOwner(_)));
        drop(gone);
        match access(&d, true).unwrap() {
            Access::UnknownOwner(sid) => assert!(sid.starts_with("S-1-5-21-"), "{sid}"),
            a => panic!("{a:?}"),
        }
        // The dead account's entry goes with it; one of a live account that may write does not.
        run("icacls", &[p, "/grant", "*S-1-5-11:M"]);
        match access(&d, false).unwrap() {
            Access::OtherOwner(why) => assert!(why.contains("does not know"), "{why}"),
            a => panic!("{a:?}"),
        }
        // Restricting it makes it this user's.
        restrict(&d).unwrap();
        assert!(owned_by_me(&d));
        assert_eq!(access(&d, true).unwrap(), Access::Private);
    }

    #[test]
    fn a_junction_another_account_owns_is_a_foreign_link() {
        let Some(other) = OtherAccount::new("lnk") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        restrict(&target).unwrap();
        let link = dir.path().join("link");
        run(
            "cmd",
            &[
                "/c",
                "mklink",
                "/J",
                link.to_str().unwrap(),
                target.to_str().unwrap(),
            ],
        );
        // This user's own junction to its own folder: judged by the folder.
        assert_eq!(access(&link, true).unwrap(), Access::Private);
        // The junction itself (/L), not its target, now belongs to the other account.
        run(
            "icacls",
            &[link.to_str().unwrap(), "/setowner", &other.0, "/L"],
        );
        match access(&link, false).unwrap() {
            Access::ForeignLink(who) => assert!(who.ends_with(&other.0), "{who}"),
            a => panic!("{a:?}"),
        }
        assert_eq!(
            access(&target, true).unwrap(),
            Access::Private,
            "the target is unchanged"
        );
    }

    #[test]
    fn on_a_network_path_another_owner_is_reported_not_refused() {
        let Some(other) = OtherAccount::new("net") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("shared");
        fs::create_dir(&d).unwrap();
        other.plant(&d);
        assert!(matches!(access(&d, false).unwrap(), Access::OtherOwner(_)));
        // The same folder through the administrative share of this computer: a network path.
        let local = std::path::absolute(&d).unwrap();
        let text = local.to_str().unwrap();
        let unc = format!(r"\\localhost\{}${}", &text[..1], &text[2..]);
        if fs::metadata(&unc).is_err() {
            assert!(
                std::env::var_os("CI").is_none(),
                "no administrative share for {unc}"
            );
            return;
        }
        match access(Path::new(&unc), false).unwrap() {
            Access::NetworkOwner(who) => assert!(who.ends_with(&other.0), "{who}"),
            a => panic!("{a:?}"),
        }
        // An entry that lets every signed-in user change it is refused there too.
        run("icacls", &[d.to_str().unwrap(), "/grant", "*S-1-5-11:M"]);
        match access(Path::new(&unc), false).unwrap() {
            Access::OtherOwner(why) => assert!(why.contains("network drive"), "{why}"),
            a => panic!("{a:?}"),
        }
    }
}

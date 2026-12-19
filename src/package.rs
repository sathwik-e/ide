//! Whether QStar runs from its Microsoft Store (MSIX) package. The Store
//! version updates through the Store, and its `qstar` command is the
//! package's app execution alias.

#[cfg(windows)]
pub fn is_store() -> bool {
    use std::sync::OnceLock;
    static STORE: OnceLock<bool> = OnceLock::new();
    *STORE.get_or_init(|| {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentPackageFullName(len: *mut u32, name: *mut u16) -> i32;
        }
        const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
        let mut len = 0u32;
        // Packaged: asks for a bigger buffer. Not packaged:
        // APPMODEL_ERROR_NO_PACKAGE.
        unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) == ERROR_INSUFFICIENT_BUFFER }
    })
}

#[cfg(not(windows))]
pub fn is_store() -> bool {
    false
}

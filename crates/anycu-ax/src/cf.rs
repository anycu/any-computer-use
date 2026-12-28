//! Owned CoreFoundation references and conversions.

use anycu_sys::*;
use std::ffi::{CStr, c_char};

/// An owned (+1) CoreFoundation reference. Released on drop.
pub struct CfRef(CFTypeRef);

// CF objects used here (strings, arrays, numbers, AX elements) are immutable or
// internally synchronised, and AX calls are thread-safe.
unsafe impl Send for CfRef {}
unsafe impl Sync for CfRef {}

impl CfRef {
    /// Takes ownership of a +1 reference. Returns `None` for null.
    pub fn from_owned(r: CFTypeRef) -> Option<Self> {
        // Not `then_some(Self(r))`: that builds (and drops, so releases) the
        // wrapper even for null, and CFRelease(NULL) crashes.
        if r.is_null() { None } else { Some(Self(r)) }
    }

    /// Retains a +0 reference. Returns `None` for null.
    pub fn from_borrowed(r: CFTypeRef) -> Option<Self> {
        (!r.is_null()).then(|| Self(unsafe { CFRetain(r) }))
    }

    pub fn as_ptr(&self) -> CFTypeRef {
        self.0
    }

    pub fn type_id(&self) -> CFTypeID {
        unsafe { CFGetTypeID(self.0) }
    }
}

impl Clone for CfRef {
    fn clone(&self) -> Self {
        Self(unsafe { CFRetain(self.0) })
    }
}

impl Drop for CfRef {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}

pub fn cfstr(s: &str) -> CfRef {
    let r = unsafe {
        CFStringCreateWithBytes(
            std::ptr::null(),
            s.as_ptr(),
            s.len() as CFIndex,
            kCFStringEncodingUTF8,
            0,
        )
    };
    CfRef::from_owned(r).expect("CFStringCreateWithBytes failed")
}

/// Converts a CFString (+0) to a Rust String.
pub fn string_from(r: CFStringRef) -> String {
    unsafe {
        let p = CFStringGetCStringPtr(r, kCFStringEncodingUTF8);
        if !p.is_null() {
            return CStr::from_ptr(p).to_string_lossy().into_owned();
        }
        let len = CFStringGetLength(r);
        let cap = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
        let mut buf = vec![0u8; cap as usize];
        if CFStringGetCString(
            r,
            buf.as_mut_ptr() as *mut c_char,
            cap,
            kCFStringEncodingUTF8,
        ) != 0
        {
            CStr::from_ptr(buf.as_ptr() as *const c_char)
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        }
    }
}

/// Builds a CFArray of CFStrings. The array retains its values.
pub fn cfstr_array(items: &[CfRef]) -> CfRef {
    let ptrs: Vec<CFTypeRef> = items.iter().map(|c| c.as_ptr()).collect();
    let r = unsafe {
        CFArrayCreate(
            std::ptr::null(),
            ptrs.as_ptr(),
            ptrs.len() as CFIndex,
            &kCFTypeArrayCallBacks,
        )
    };
    CfRef::from_owned(r).expect("CFArrayCreate failed")
}

/// Borrowed items of a CFArray, each retained into a `CfRef`.
pub fn array_items(a: CFArrayRef) -> Vec<CfRef> {
    let n = unsafe { CFArrayGetCount(a) };
    (0..n)
        .filter_map(|i| CfRef::from_borrowed(unsafe { CFArrayGetValueAtIndex(a, i) }))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn null_is_none_and_never_released() {
        assert!(super::CfRef::from_owned(std::ptr::null()).is_none());
        assert!(super::CfRef::from_borrowed(std::ptr::null()).is_none());
    }
}

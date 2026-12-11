use std::{
    borrow::Cow,
    cell::UnsafeCell,
    ffi::{c_char, CString},
    fmt::Formatter,
    str::Utf8Error,
};

macro_rules! c_enum {
    (
        #[repr($type: ident)]
        $(#[try_from($try_from_kind: ident, $try_from_fmtstr: literal)])?
        enum $name: ident {
        $($key: ident = $value: literal),* $(,)?
    }) => {
        #[repr($type)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum $name {
            $($key = $value,)*
        }

        impl $name {
            const fn from_value(value: $type) -> Option<Self> {
                match value {
                    $($value => Some(Self::$key),)*
                    _ => None
                }
            }

            $(fn try_from_value(value: $type) -> Result<Self, $crate::capi::CError> {
                Self::from_value(value).ok_or_else(||
                    $crate::capi::CError::new(
                        $crate::capi::ErrorKind::$try_from_kind,
                        format!($try_from_fmtstr, value = value)
                    )
                )
            })?
        }
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i16)]
enum ErrorKind {
    Other = -1,
    InvalidArgument = -2,

    UnrecognizedFormat = -11,
}

#[derive(Debug)]
struct CError {
    kind: ErrorKind,
    context: Option<Box<dyn std::error::Error + 'static>>,
    message: Option<Cow<'static, str>>,
}

impl CError {
    pub fn new(kind: ErrorKind, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            kind,
            context: None,
            message: Some(message.into()),
        }
    }

    pub fn from_error(error: impl std::error::Error + 'static) -> Self {
        Self {
            kind: ErrorKind::Other,
            context: Some(Box::new(error)),
            message: None,
        }
    }
}

impl std::fmt::Display for CError {
    fn fmt(&self, fmt: &mut Formatter<'_>) -> std::fmt::Result {
        if let Some(message) = self.message.as_ref() {
            fmt.write_str(message)?;
        }

        let mut first = self.message.is_none();
        let mut context = self.context.as_deref();
        while let Some(err) = context {
            if !first {
                fmt.write_str(": ")?;
            }
            std::fmt::Display::fmt(err, fmt)?;
            context = err.source();
            first = false;
        }

        Ok(())
    }
}

impl std::error::Error for CError {}

struct LastError {
    string: CString,
}

thread_local! {
    static LAST_ERROR: UnsafeCell<Option<LastError>> = const { UnsafeCell::new(None) };
}

fn fill_last_error(error: CError) {
    LAST_ERROR.with(|x| unsafe {
        (*x.get()) = Some(LastError {
            string: CString::new(error.to_string()).unwrap(),
        });
    })
}

trait CErrorReturn {
    fn from(err: &CError) -> Self;
}

impl<T> CErrorReturn for *mut T {
    fn from(_: &CError) -> Self {
        std::ptr::null_mut()
    }
}

impl<T> CErrorReturn for *const T {
    fn from(_: &CError) -> Self {
        std::ptr::null()
    }
}

impl CErrorReturn for i64 {
    fn from(e: &CError) -> Self {
        e.kind as _
    }
}

impl CErrorReturn for i32 {
    fn from(e: &CError) -> Self {
        e.kind as _
    }
}

impl CErrorReturn for i16 {
    fn from(e: &CError) -> Self {
        e.kind as _
    }
}

macro_rules! cthrow {
    ($error: expr) => {{
        return {
            let error = $error;
            let ret = $crate::capi::CErrorReturn::from(&error);
            $crate::capi::fill_last_error(error);
            ret
        };
    }};
    ($kind: ident, $message: expr) => {
        cthrow!($crate::capi::CError::new(
            $crate::capi::ErrorKind::$kind,
            $message
        ))
    };
}

macro_rules! ctry {
    ($result: expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => cthrow!($crate::capi::CError::from_error(error)),
        }
    };
}

unsafe fn str_from_utf8_arg<'a>(ptr: *const c_char, len: usize) -> Result<&'a str, Utf8Error> {
    if len == 0 {
        // Rust slices must have non-null data pointers but in C it's common to
        // use null data pointers for zero-length arrays/strings.
        return Ok("");
    }

    std::str::from_utf8(std::slice::from_raw_parts(ptr.cast::<u8>(), len))
}

mod library;
mod renderer;
mod subtitles;
#[cfg(target_arch = "wasm32")]
mod wasm;

#[unsafe(no_mangle)]
unsafe extern "C" fn sbr_get_last_error_string() -> *const c_char {
    LAST_ERROR.with(|x| {
        (*x.get())
            .as_ref()
            .map_or(std::ptr::null(), |e| e.string.as_ptr())
    })
}

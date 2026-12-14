//! Keep the private ABI linkable on targets without actor worker support.
//! No handles or callbacks can be created on these platforms.
use crate::control::Token;
use std::ffi::c_void;
type Entry = unsafe extern "C" fn(*mut c_void, usize);

macro_rules! stubs {
    ($result:ty, $value:expr; $( $name:ident ( $( $arg:ty ),* ); )*) => {$(
        #[unsafe(no_mangle)]
        extern "C" fn $name( $( _: $arg ),* ) -> $result { $value }
    )*};
}

stubs! { *const u8, std::ptr::null();
    plenty_blocking_input(*mut c_void, *mut usize);
}

stubs! { u64, 0;
    plenty_blocking_deadline(*mut c_void);
    plenty_blocking_home_epoch(i64);
    plenty_blocking_notice_actor(u64, u64, u64);
    plenty_blocking_notice_inc(u64, u64, u64);
}

stubs! { *mut c_void, std::ptr::null_mut();
    plenty_blocking_token(*mut c_void);
    plenty_blocking_token_owned(*mut c_void);
}

stubs! { (), ();
    plenty_blocking_publish(*mut c_void, u32, *const u8, usize);
    plenty_blocking_publish_storage(*mut c_void, i64, *const u8, usize, usize);
    plenty_blocking_publish_error(*mut c_void, u64);
}

stubs! { i64, -12;
    plenty_blocking_open(i64, i64, i64, i64, i64);
    plenty_blocking_attach(u64);
    plenty_blocking_detach(u64, u64);
    plenty_blocking_close(u64, i64);
    plenty_blocking_drop(u64);
    plenty_blocking_fd(u64);
    plenty_blocking_clear_fd(u64);
    plenty_blocking_submit(u64, u64, u64, u64, i64, i64, Entry, usize, usize, i64, u64, *const u8, usize, usize);
    plenty_blocking_notice(u64, u64, i64);
    plenty_blocking_peek(u64, u64, u64, u64, u64, usize);
    plenty_blocking_size(u64, u64, u64, u64, u64, usize);
    plenty_blocking_take(u64, u64, u64, u64, u64, usize, *mut u8, usize, usize);
    plenty_blocking_abandon(u64, u64, u64, u64, u64, usize);
    plenty_blocking_retire(u64, u64, u64, u64);
    plenty_blocking_input_len(*mut c_void);
    plenty_blocking_input_copy(*mut c_void, *mut u8, usize, usize);
    plenty_blocking_mail(u64, u64, u64, u64);
    plenty_blocking_has_mail(u64, u64, u64, u64);
    plenty_blocking_watch(u64, u64, i64, u64);
    plenty_blocking_wait(u64, u64, *const Token);
    plenty_blocking_wait_poll(u64, u64, u64);
}

//! `zed-async-tar` only calls `set`. The current crate implements the same operation
//! without the Linux `ENOATTR` compatibility constant removed from libc.

pub use xattr_current::set;

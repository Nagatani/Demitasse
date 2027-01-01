/// `Result` のエラーを、標準ライブラリの各モジュールの戻り値の形にして返す
macro_rules! try_vm {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(outcome) => return Some(Err(outcome)),
        }
    };
}

mod format_check;
mod host_files;
mod charset;
pub mod clock;
pub mod locale;
mod nested;
mod null_args;
mod null_message;
pub mod random;
pub mod hash_table;
pub mod views;
pub mod stdlib_io;
pub mod stdlib_lang_stream;
pub mod stdlib_bigint;
pub mod stdlib_math;
pub mod stdlib_number_format;
mod stdlib_output;
pub mod stdlib_regex;
pub mod stdlib_stream;
mod fdlibm;
mod stdlib_more;
pub mod stdlib_text_time;
pub mod stdlib_time;
pub mod stdlib_util;
pub mod stdlib_util_extra;
pub mod value;
pub mod vm;
mod zone;

pub use value::Value;
pub use vm::{Vm, VmConfig, VmOutcome};

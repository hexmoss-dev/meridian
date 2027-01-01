//! Desktop Exec command splitting, file URI decoding, shortcut accelerators,
//! and cgroup scope extraction.

#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use meridian_desktop::{Target, accelerator, access, exec};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    let _ = exec::split(text);
    let _ = exec::path_of_uri(text);

    let uri_target = Target::of_uri(text);
    let _ = uri_target.local_path();
    let _ = uri_target.uri();

    let arg_target = Target::of_argument_in(text, Some(Path::new("/tmp")));
    let _ = arg_target.local_path();

    let _ = accelerator::parse(text);
    let _ = access::scope_unit_in(text);
});

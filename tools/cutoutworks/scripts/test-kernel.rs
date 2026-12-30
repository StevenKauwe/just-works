//! The kernels alone as a WebAssembly module, for test-kernel.mjs.
#![allow(dead_code)]

#[path = "../crates/birefnet/src/kernel.rs"]
mod kernel;

#[unsafe(no_mangle)]
pub extern "C" fn check() {
    kernel::check();
}

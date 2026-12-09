# Local build compatibility patch

Source: [proc-macro-error2 2.0.1](https://crates.io/crates/proc-macro-error2/2.0.1), archive SHA-256:
`11ec05c52be0a07b08061f7dd003e7d7092e0472bc731b4af7bb1ef876109802`.

The build sources and license texts come from that archive. The only Rust change
makes `extern crate proc_macro` public, matching the existing re-export and
fixing Rust's [future-incompatibility diagnostic](https://github.com/rust-lang/rust/issues/127909).
This copy omits upstream tests and their manifest entries. Remove the patch
when GPUI's dependency graph no longer needs this crate.
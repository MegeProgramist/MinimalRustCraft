# Host-link helper objects

These files are only for linking **host** build scripts and proc-macros on this
build machine, which has no C compiler or system linker:

- `crt1.o`, `crti.o`, `crtn.o`
- `libc_nonshared.a`, `libdl.a`, `libpthread.a`, `librt.a`, `libutil.a`
- small linker scripts `libc.so`, `libm.so`, `libgcc_s.so`

They were extracted from Debian `libc6-dev_2.44-5_amd64.deb` (glibc, LGPL);
the linker scripts point at the host's glibc runtime (`/usr/lib/x86_64-linux-gnu`).
They are used by `tools/rust-lld` together with the Rust toolchain's bundled
`rust-lld`. Final server artifacts do not link against glibc: they are built for
`x86_64-unknown-linux-musl` with Rust's self-contained static musl libc.

On a machine with a working `cc`/`gcc`, the host-target linker override in
`.cargo/config.toml` is unnecessary and this directory can be removed.

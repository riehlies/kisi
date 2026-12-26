//! kisi.mjs's engine is built for `wasm32-wasip1-threads`: threads on one shared memory. As a library it needs the
//! reactor start-up object of wasi-libc (it sets up the main thread), and room for the largest solutions.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("TARGET").as_deref() != Ok("wasm32-wasip1-threads") {
        return;
    }
    let rustc = std::env::var("RUSTC").unwrap();
    let out = std::process::Command::new(rustc).args(["--print", "sysroot"]).output().expect("rustc --print sysroot");
    let sysroot = String::from_utf8(out.stdout).expect("a sysroot path");
    println!(
        "cargo:rustc-cdylib-link-arg={}/lib/rustlib/wasm32-wasip1-threads/lib/self-contained/crt1-reactor.o",
        sysroot.trim()
    );
    for arg in ["--export=_initialize", "--export=wasi_thread_start", "--max-memory=4294967296"] {
        println!("cargo:rustc-cdylib-link-arg={arg}");
    }
}

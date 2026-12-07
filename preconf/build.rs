fn main() {
    // The proto sits next to this build script, at the crate root.
    const PROTO: &str = "preconf.proto";

    tonic_prost_build::configure()
        // Map `bytes` fields to `prost::bytes::Bytes` so the transaction payload is not copied.
        .bytes(".")
        .build_server(false)
        .compile_protos(&[PROTO], &["."])
        .expect("compile preconf.proto");

    println!("cargo:rerun-if-changed={PROTO}");
}

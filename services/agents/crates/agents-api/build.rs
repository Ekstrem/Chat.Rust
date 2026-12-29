fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Exact copy from Chat@af970aeb3aaa2ea550213a4a21487460711341fb.
    let schema = "proto/agents_query_v1.proto";
    println!("cargo:rerun-if-changed={schema}");
    let mut prost = prost_build::Config::new();
    prost.protoc_executable(protoc_bin_vendored::protoc_bin_path()?);
    tonic_build::configure().compile_protos_with_config(prost, &[schema], &["proto"])?;
    Ok(())
}

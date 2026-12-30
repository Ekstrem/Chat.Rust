fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Exact copy from Chat@15889ded769b25acb8ca930bdcf6c92db2ca94dd.
    let schema = "proto/access-verdict-v1.proto";
    println!("cargo:rerun-if-changed={schema}");
    let mut prost = prost_build::Config::new();
    prost.protoc_executable(protoc_bin_vendored::protoc_bin_path()?);
    tonic_build::configure()
        .server_mod_attribute(".", "#[cfg(test)]")
        .compile_protos_with_config(prost, &[schema], &["proto"])?;
    Ok(())
}

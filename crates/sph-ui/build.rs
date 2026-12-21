fn main() {
    // Use the Fluent style on every platform for a consistent look (it follows the OS
    // light/dark setting). Images are embedded in the exe (Slint's default for Rust, made
    // explicit): the app is one portable file and never reads its UI assets from disk.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("../sph-app/ui/app.slint", config).expect("Slint UI failed to compile");
}

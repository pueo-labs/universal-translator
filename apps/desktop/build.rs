fn main() {
    // Element names and types let the headless tests find controls. Release
    // builds leave them out.
    let debug_info = std::env::var("PROFILE").is_ok_and(|profile| profile != "release");
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug_info);
    slint_build::compile_with_config("ui/app.slint", config).expect("failed to compile Slint UI");
}

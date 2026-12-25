fn main() {
    // Dial draws its own widgets; the style only matters for the defaults.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("the interface compiles");
}

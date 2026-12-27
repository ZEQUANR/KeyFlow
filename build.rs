fn main() {
    println!("cargo:rerun-if-changed=src/KeyFlow.ico");
    winresource::WindowsResource::new()
        .set_icon("src/KeyFlow.ico")
        .set("FileDescription", "键序 · 键鼠宏")
        .set("ProductName", "KeyFlow")
        .compile()
        .unwrap();
    slint_build::compile_with_config(
        "src/editor.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent-light".into()),
    )
    .unwrap();
}

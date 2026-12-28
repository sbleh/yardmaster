//! Gives the Windows executable its icon and version information.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/AppIcon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../assets/icon/AppIcon.ico")
        .set("ProductName", "Yardmaster")
        .set("FileDescription", "Yardmaster")
        .compile()
        .expect("embed the Windows icon");
}

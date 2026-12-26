//! Windows programs carry their icon and version details inside.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/quicktube.ico");
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../../assets/icons/quicktube.ico");
        r.set("ProductName", "QuickTube Desktop").set("FileDescription", "QuickTube Desktop browser");
        if let Err(e) = r.compile() {
            panic!("the icon can't be added: {e}");
        }
    }
}

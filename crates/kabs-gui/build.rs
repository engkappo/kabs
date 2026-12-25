//! Give the Windows program an icon and version details.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/kabs.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("../../assets/kabs.ico");
        resource.set("ProductName", "Kabs");
        resource.set("FileDescription", "Kabs archiver");
        resource.set("CompanyName", "TechSense");
        resource
            .compile()
            .expect("could not compile the Windows resource");
    }
}

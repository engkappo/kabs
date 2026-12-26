//! Give the DLL version details, as the programs have.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set("ProductName", "Kabs");
        resource.set("FileDescription", "Kabs right-click menu");
        resource.set("CompanyName", "TechSense");
        resource
            .compile()
            .expect("could not compile the Windows resource");
    }
}

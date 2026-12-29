fn main() {
    println!("cargo:rerun-if-changed=protocols");
    for entry in std::fs::read_dir("protocols").expect("read protocols directory") {
        let path = entry.expect("protocol directory entry").path();
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

fn main() {
    println!("cargo:rustc-link-lib=framework=MapKit");
    // The reel grade on the native pane: CIFilter lives in CoreImage.
    println!("cargo:rustc-link-lib=framework=CoreImage");
    tauri_build::build();
}

fn main() {
    // Windows 资源由构建脚本生成；只替换 ICO 时也必须重新编译资源。
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build();
}

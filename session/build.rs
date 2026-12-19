fn main() {
    // Windows shows the program's own icon on the taskbar.
    embed_resource::compile("icon.rc", embed_resource::NONE).manifest_optional().unwrap();
}

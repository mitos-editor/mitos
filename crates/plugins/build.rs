use wit_parser::Resolve;

fn main() {
    let path = "../plugin-sdk/wit/plugin.wit";
    println!("cargo:rerun-if-changed={path}");
    let mut resolve = Resolve::default();
    let id = resolve.push_file(path).expect("parse the plugin interface");
    let version = resolve.packages[id]
        .name
        .version
        .as_ref()
        .expect("the plugin interface must have a version");
    println!("cargo:rustc-env=MITOS_PLUGIN_API_VERSION={version}");
}

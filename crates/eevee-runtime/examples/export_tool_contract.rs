use eevee_runtime::ToolRegistry;
use serde_json::json;

fn main() {
    let contract = json!({
        "tools": ToolRegistry::eevee_defaults().descriptors(),
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&contract).expect("tool contract serializes")
    );
}

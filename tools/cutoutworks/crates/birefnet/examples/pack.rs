//! Pack the authors' file: `cargo run --release -p birefnet --example pack -- model.safetensors birefnet-v2-fp4.safetensors`
fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to] = args.as_slice() else {
        return Err("give the authors' file and the one to write".into());
    };
    let mut packer = birefnet::Packer::default();
    packer.push(&std::fs::read(from).map_err(|e| format!("{from}: {e}"))?)?;
    std::fs::write(to, packer.finish()?).map_err(|e| format!("{to}: {e}"))
}

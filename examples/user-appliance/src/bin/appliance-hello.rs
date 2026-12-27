fn main() {
    let name = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "from your appliance".to_owned());
    println!("Hello, {name}!");
}

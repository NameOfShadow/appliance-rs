fn main() {
    let name = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "from Appliance OS".to_owned());
    println!("Hello, {name}! This command was added by appliance-sdk.");
}

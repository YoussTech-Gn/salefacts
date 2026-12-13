fn main() {
    if let Err(error) = server::run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn main() -> anyhow::Result<()> {
    sideb::run(std::env::args().nth(1).as_deref() == Some("--desktop"))
}

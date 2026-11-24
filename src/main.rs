use clap::Parser;
use gsecret::cli::{self, Cli};

#[tokio::main]
async fn main() {
    let args = Cli::parse();
    let code = cli::run(args).await;
    std::process::exit(code);
}

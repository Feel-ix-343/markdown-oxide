use clap::Parser;
use markdown_oxide::cli;

#[tokio::main]
async fn main() {
    let cli = cli::Cli::parse();
    let result = match cli.command {
        Some(cli::Commands::Daily { date }) => std::env::current_dir()
            .map_err(anyhow::Error::from)
            .and_then(|root| cli::run_daily(date, &root)),
        Some(cli::Commands::Config) => std::env::current_dir()
            .map_err(anyhow::Error::from)
            .and_then(|root| cli::run_config(&root)),
        None => {
            markdown_oxide::server::serve_stdio().await;
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

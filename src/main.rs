use anyhow::Result;
use dotenvy::dotenv;
use ethers::providers::{Http, Provider};
use std::{sync::Arc, time::Duration};

mod types;
mod utils;
mod eth;      
mod price;    
mod uniswap;  
mod mcp;      

#[tokio::main]
async fn main() -> Result<()> {
    dotenv().ok();
    let rpc = std::env::var("ETH_RPC_URL").expect("ETH_RPC_URL is required");
    let provider = Arc::new(
        Provider::<Http>::try_from(rpc.clone())?
            .interval(Duration::from_millis(200)),
    );
    eprintln!("MCP stdio server started. RPC = {rpc}");
    mcp::run_mcp_server(provider).await
}

use anyhow::{anyhow, Result};
use ethers::prelude::*;
use ethers::providers::{Http, Provider};
use ethers::types::{Address, U256};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::sync::Arc;

// ---------- domain modules ----------
use crate::eth::{eth_balance, erc20_balance, erc20_decimals, erc20_symbol};
use crate::uniswap::quote_v3_exact_input_amount_bytes_path;
use crate::price::{
    univ3_eth_per_token,
    token_usd_via_univ3_and_chainlink,
};

// ---------- protocol types (types.rs) ----------
use crate::types::{
    BalanceRequest, BalanceResponse,
    PriceRequest,   PriceResponse,
    SwapRequest,    SwapSimulation,
};

// =============== MCP stdio server (JSON-RPC 2.0) ===============
pub async fn run_mcp_server(provider: Arc<Provider<Http>>) -> Result<()> {
    // Mainnet defaults
    let default_weth: Address = env_parse_addr("WETH", "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2")?;
    let default_quoter: Address =
        env_parse_addr("QUOTER_V2", "0x61fFE014bA17989E743c5F6cB21bF9697530B21e")?;
    let default_factory: Address =
        env_parse_addr("UNISWAP_V3_FACTORY", "0x1F98431c8aD98523631AE4a59f267346ea31F984")?;
    let default_chainlink_eth_usd: Option<Address> =
        std::env::var("CHAINLINK_ETH_USD").ok().map(|v| parse_addr(&v).unwrap());

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let Ok(line) = line else { continue };
        if line.trim().is_empty() { continue; }

        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => { write_jsonrpc_err(&mut stdout, None, format!("invalid JSON: {e}"))?; continue; }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

        let result = match method {
            "tools/list" => json!(tools_list()),

            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(json!({}));
                let resp = tools_call(
                    params,
                    provider.clone(),
                    default_weth,
                    default_quoter,
                    default_factory,
                    default_chainlink_eth_usd,
                ).await;
                json!(resp)
            }

            _ => json!({"error":{"code":-32601,"message":"method not found"}}),
        };

        let wire = json!({ "jsonrpc":"2.0","id": id,"result": result });
        writeln!(stdout, "{}", serde_json::to_string(&wire)?).ok();
        stdout.flush().ok();
    }

    Ok(())
}

// =============== tools/list ===============
fn tools_list() -> Value {
    json!({
      "tools": [
        {
          "name":"get_balance",
          "description":"Query ETH or ERC20 token balance",
          "input_schema":{
            "type":"object",
            "required":["address"],
            "properties":{
              "address":{"type":"string"},
              "token":{"type":"string"}
            }
          }
        },
        {
          "name":"get_token_price",
          "description":"Get token price in ETH or USD (Uniswap V3; USD uses Chainlink ETH/USD). Uses env: UNISWAP_V3_FACTORY, WETH, CHAINLINK_ETH_USD",
          "input_schema":{
            "type":"object",
            "required":["token"],
            "properties":{
              "token":{"type":"string"},
              "vs":{"type":"string","enum":["ETH","USD"],"default":"ETH"},
              "fee":{"type":"integer","enum":[500,3000,10000],"default":3000}
            }
          }
        },
        {
          "name":"swap_tokens",
          "description":"Simulate Uniswap V3 single-hop quote via QuoterV2 (bytes-path). No on-chain execution.",
          "input_schema":{
            "type":"object",
            "required":["from_token","to_token","amount","slippage_bps","use_v3"],
            "properties":{
              "from_token":{"type":"string"},
              "to_token":{"type":"string"},
              "amount":{"type":"string"},
              "slippage_bps":{"type":"integer"},
              "use_v3":{"type":"boolean"},
              "v3_fee":{"type":"integer","enum":[500,3000,10000]},
              "recipient":{"type":"string"}
            }
          }
        }
      ]
    })
}

// =============== tools/call dispatcher ===============
async fn tools_call(
    params: Value,
    provider: Arc<Provider<Http>>,
    default_weth: Address,
    default_quoter: Address,
    default_factory: Address,
    default_chainlink_eth_usd: Option<Address>,
) -> Value {
    let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
        return json!({"error":{"code":-32602,"message":"missing 'name'"}}); };
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    match name {
        "get_balance" => match handle_get_balance(args, provider.clone()).await {
            Ok(resp) => json!({"Ok": resp}),
            Err(e)  => json!({"Error":{"code":-32000,"message":e.to_string()}}),
        },
        "get_token_price" => match handle_get_token_price(
            args, provider.clone(), default_factory, default_weth, default_chainlink_eth_usd
        ).await {
            Ok(resp) => json!({"Ok": resp}),
            Err(e)  => json!({"Error":{"code":-32000,"message":e.to_string()}}),
        },
        "swap_tokens" => match handle_swap_tokens(args, provider.clone(), default_quoter).await {
            Ok(resp) => json!({"Ok": resp}),
            Err(e)  => json!({"Error":{"code":-32000,"message":e.to_string()}}),
        },
        other => json!({"Error":{"code":-32601,"message":format!("unknown tool: {other}")}}),
    }
}

// =============== Handlers ===============
async fn handle_get_balance(args: Value, provider: Arc<Provider<Http>>) -> Result<BalanceResponse> {
    let req: BalanceRequest = serde_json::from_value(args)?;
    let who = parse_addr(&req.address)?;
    if let Some(token_hex) = req.token {
        let token = parse_addr(&token_hex)?;
        let raw  = erc20_balance(&provider, &token, &who).await?;
        let dec  = erc20_decimals(&provider, &token).await.unwrap_or(18);
        let sym  = erc20_symbol(&provider, &token).await.unwrap_or_else(|_| "UNKNOWN".into());
        let amount = u256_to_decimal_scaled(raw, dec)?;
        Ok(BalanceResponse { symbol: sym, decimals: dec, amount })
    } else {
        let wei = eth_balance(&provider, &who).await?;
        let amount = u256_to_decimal_scaled(wei, 18)?;
        Ok(BalanceResponse { symbol: "ETH".into(), decimals: 18, amount })
    }
}

/// 价格处理：**改为调用你贴出来的 price.rs 四个接口**
async fn handle_get_token_price(
    args: Value,
    provider: Arc<Provider<Http>>,
    factory: Address,
    weth: Address,
    chainlink_eth_usd_opt: Option<Address>,
) -> Result<PriceResponse> {
    let req: PriceRequest = serde_json::from_value(args)?;
    let token = parse_addr(&req.token)?;
    let vs = req.vs.clone().unwrap_or_else(|| "ETH".to_string()).to_uppercase();
    let fee = req.fee.unwrap_or(3000);

    // 直接复用你在 price.rs 已实现的“高层函数”
    let price: Decimal = if vs == "ETH" {
        // ETH per token
        univ3_eth_per_token(&provider, &factory, &token, &weth, fee).await?
    } else if vs == "USD" {
        let agg = chainlink_eth_usd_opt
            .ok_or_else(|| anyhow!("CHAINLINK_ETH_USD is required for vs=USD"))?;
        token_usd_via_univ3_and_chainlink(&provider, &factory, &token, &weth, fee, &agg).await?
    } else {
        return Err(anyhow!("unsupported vs: {}", vs));
    };

    Ok(PriceResponse {
        token: format_address(token),
        vs,
        price,
    })
}

async fn handle_swap_tokens(
    args: Value,
    provider: Arc<Provider<Http>>,
    default_quoter: Address,
) -> Result<SwapSimulation> {
    let req: SwapRequest = serde_json::from_value(args)?;
    if !req.use_v3 {
        return Err(anyhow!("only V3 simulation is supported in this server"));
    }
    let fee = req.v3_fee.unwrap_or(3000);
    let from = parse_addr(&req.from_token)?;
    let to   = parse_addr(&req.to_token)?;
    let amount_in = U256::from_dec_str(&req.amount)?; // raw units

    let estimated = quote_v3_exact_input_amount_bytes_path(
        &provider, default_quoter, &[(from, fee, to)], amount_in
    ).await?;

    let gas_price = provider.get_gas_price().await.unwrap_or(U256::zero());

    Ok(SwapSimulation{
        router: "UniswapV3/QuoterV2".into(),
        method: "quoteExactInput(bytes)".into(),
        estimated_output: estimated.to_string(),
        gas_estimate: 0,                        // view call
        gas_price_wei: gas_price.to_string(),
        route_hint: Some(format!("{}->({})->{}", format_address(from), fee, format_address(to))),
    })
}

// =============== helpers ===============
fn env_parse_addr(key: &str, default_hex: &str) -> Result<Address> {
    if let Ok(v) = std::env::var(key) { parse_addr(&v) } else { parse_addr(default_hex) }
}
fn parse_addr(s: &str) -> Result<Address> {
    let s = s.strip_prefix("0x").unwrap_or(s);
    Ok(Address::from_slice(&hex::decode(s)?))
}
fn format_address(a: Address) -> String {
    format!("{:#x}", a)
}
fn u256_to_decimal_scaled(raw: U256, decimals: u8) -> Result<Decimal> {
    use rust_decimal::prelude::FromPrimitive;
    let n = Decimal::from_str_exact(&raw.to_string())
        .map_err(|e| anyhow!("Decimal parse: {e}"))?;
    let denom = Decimal::from_u128(10u128.pow(decimals as u32)).ok_or_else(|| anyhow!("denom overflow"))?;
    Ok(n / denom)
}
fn write_jsonrpc_err(out: &mut impl Write, id: Option<Value>, msg: String) -> Result<()> {
    let resp = json!({"jsonrpc":"2.0","id": id.unwrap_or(json!(null)),"error":{"code":-32000,"message":msg}});
    writeln!(out, "{}", serde_json::to_string(&resp)?)?;
    out.flush()?;
    Ok(())
}

